use color_eyre::eyre::{eyre, Result};
use log::warn;

use crate::class_loader::constant_pool::CpInfoInfoEnum;
use crate::runtime::{errors, jvm::*, types};
use crate::utils::ju4;

/// Whether a native method of this class may be in a library that was loaded: the VM has
/// those of the classes of the JDK itself.
fn may_be_in_a_library(class_name: &str) -> bool {
    const JDK: [&str; 5] = ["java/", "javax/", "jdk/", "sun/", "com/sun/"];
    class_name.starts_with("com/sun/jna/") || !JDK.iter().any(|package| class_name.starts_with(package))
}

impl JavaThread {
  /// Call a native method by name: link it, then call it. Sites with a link
  /// cache use `call_native_linked` instead. `is_static` is the method's
  /// ACC_STATIC (invokestatic vs. a receiver-taking invoke).
  pub(crate) fn call_native(
    &mut self,
    is_static: bool,
    class_name: &str,
    name: &str,
    type_str: &str,
  ) -> Result<()> {
    let linked = crate::native::native_args::LinkedNative::link(class_name, name, type_str);
    self.call_native_entry(&linked, is_static, class_name, name, type_str)
  }

  /// Call a resolved native method through its own link (HotSpot
  /// Method::_native_function): linked once per method, keyed by its
  /// declaring class, name and descriptor.
  #[inline]
  pub(crate) fn call_native_method(&mut self, method: &crate::class_loader::methods::MethodInfo) -> Result<()> {
    let holder = method.holder();
    if holder.is_null() {
      return Err(eyre!("native method {}{} has no holder", method.get_name(), method.get_descriptor()));
    }
    // SAFETY: the holder is a Box-pinned ClassFile (see MethodInfo::holder).
    let class_name = unsafe { &*holder }.get_name();
    self.call_native_linked(&method.native_link, method.is_static(), class_name, method.get_name(), method.get_descriptor())
  }

  /// Call a native through a call site's link cache: the lookup runs once
  /// per site, later calls go straight to the handler.
  #[inline]
  pub(crate) fn call_native_linked(
    &mut self,
    link: &crate::native::native_args::NativeLink,
    is_static: bool,
    class_name: &str,
    name: &str,
    type_str: &str,
  ) -> Result<()> {
    self.call_native_entry(link.get_or_link(class_name, name, type_str), is_static, class_name, name, type_str)
  }

  /// The native call (HotSpot's native method entry): the signature handler
  /// pops the arguments off the caller's operand stack per the descriptor,
  /// the linked function runs, and the result handler pushes its value per
  /// the return type.
  #[inline]
  pub(crate) fn call_native_entry(
    &mut self,
    linked: &crate::native::native_args::LinkedNative,
    is_static: bool,
    class_name: &str,
    name: &str,
    type_str: &str,
  ) -> Result<()> {
    use crate::native::native_args::NativeEntry;
    if let NativeEntry::Intrinsic(f) = linked.entry {
      f(self, class_name, name, type_str)?;
      return Ok(());
    }
    let args = self.pop_native_args_sig(&linked.sig, is_static)?;
    let value = self.run_native(linked, &args, class_name, name, type_str)?;
    self.push_native_result_kind(value, linked.sig.ret())
  }

  /// Run a native on arguments that are no longer on the operand stack.
  #[inline(always)]
  pub(crate) fn run_native(
    &mut self,
    linked: &crate::native::native_args::LinkedNative,
    args: &crate::native::native_args::NativeArgs,
    class_name: &str,
    name: &str,
    type_str: &str,
  ) -> Result<types::Slot> {
    use crate::native::native_args::NativeEntry;
    match linked.entry {
      NativeEntry::Native(f) => self.in_native_frame(linked, |jvm| f(jvm, args, class_name, name, type_str)),
      NativeEntry::Intrinsic(_) => Err(eyre!("{class_name}.{name}{type_str} takes its arguments from the operand stack")),
      NativeEntry::Jni => self.in_native_frame(linked, |jvm| match jvm.try_jni_dispatch(linked.method, args, class_name, type_str)? {
        Some(v) => Ok(v),
        None => Self::lookup_builtin_native(class_name, name, type_str)(jvm, args, class_name, name, type_str),
      }),
    }
  }

  /// Run a native with its frame in place. An error is turned into its Java
  /// exception while the frame is still there, for the stack trace.
  #[inline(always)]
  fn in_native_frame(
    &mut self,
    linked: &crate::native::native_args::LinkedNative,
    f: impl FnOnce(&mut Self) -> Result<types::Slot>,
  ) -> Result<types::Slot> {
    let frame = crate::native::native_args::NativeFrame { linked, depth: self.frames.len(), prev: self.native_frame };
    self.native_frame = &frame;
    let result = f(self).map_err(|e| self.report_to_exception(&e).into());
    self.native_frame = frame.prev;
    result
  }

  /// Result handler (HotSpot AbstractInterpreter::result_handler): push a
  /// native's return value with its descriptor's width. Nothing is pushed
  /// for a void native or one that threw (the exception unwinds the frame).
  #[inline]
  #[cfg(test)]
  pub(crate) fn push_native_result(&mut self, value: types::Slot, type_str: &str) -> Result<()> {
    self.push_native_result_kind(value, crate::native::native_args::NativeSignature::parse(type_str).ret())
  }

  /// Result handler for a precomputed return kind (descriptor char).
  #[inline(always)]
  pub(crate) fn push_native_result_kind(&mut self, value: types::Slot, ret: u8) -> Result<()> {
    if self.has_pending() { return Ok(()); }
    match ret {
      b'V' => Ok(()),
      b'J' | b'D' => self.push_stack_cat2(value),
      _ => self.push_stack(value),
    }
  }

  /// Link a native method (HotSpot NativeLookup::lookup): select its handler
  /// from the method's class, name and descriptor. Runs once per call site.
  ///
  /// The signature-polymorphic MethodHandle/VarHandle invokers are
  /// method-handle intrinsics (`registerNatives` excluded: the generic no-op
  /// arm handles it). Classes whose natives live in a System.load'ed library
  /// (`may_be_in_a_library`) bind through dlsym; everything else is a
  /// built-in.
  pub(crate) fn lookup_native(class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeEntry {
    use crate::native::native_args::NativeEntry;
    if name != "registerNatives" {
      match class_name {
        "java/lang/invoke/MethodHandle" =>
          return NativeEntry::Intrinsic(Self::lookup_java_lang_invoke_methodhandle(class_name, name, type_str)),
        "java/lang/invoke/VarHandle" =>
          return NativeEntry::Intrinsic(Self::lookup_java_lang_invoke_varhandle(class_name, name, type_str)),
        _ => {}
      }
    }
    if may_be_in_a_library(class_name) {
      return NativeEntry::Jni;
    }
    NativeEntry::Native(Self::lookup_builtin_native(class_name, name, type_str))
  }

  /// A native method with no handler: reported like HotSpot's
  /// UnsatisfiedLinkError path, as an unimplemented native.
  pub(crate) fn native_miss(class_name: &str, name: &str, type_str: &str) -> color_eyre::eyre::Report {
    eprintln!("[NATIVE_MISS] {} {} {}", class_name, name, type_str);
    eyre!(errors::InternalError::NativeNotImplemented(
      class_name.to_string(), name.to_owned(), type_str.to_owned()
    ))
  }

  /// Built-in natives (HotSpot NativeLookup over the VM's own native
  /// entries): select the handler once per call site; the site caches it.
  #[allow(unused_variables)]
  pub(crate) fn lookup_builtin_native(class_name: &str, name: &str, type_str: &str) -> crate::native::native_args::NativeFn {
    if let Some(native) = Self::lookup_process(class_name, name) { return native; }
    if let Some(native) = Self::lookup_mapped_memory(class_name, name) { return native; }
    #[cfg(target_os = "linux")]
    if let Some(native) = Self::lookup_network(class_name, name) { return native; }
    match (class_name, name, type_str) {
      // ── java.lang.System ───────────────────────────────────────────
      ("java/lang/System", "currentTimeMillis", "()J") => Self::nat_system_current_time_millis,

      // ── java.lang.Runtime ─────────────────────────────────────────
      // All four are `public native` instance methods → invokevirtual
      // → receiver on the stack; the dispatcher's signature handler pops it.
      ("java/lang/Runtime", "availableProcessors", "()I") => Self::nat_runtime_available_processors,
      ("java/lang/Runtime", "maxMemory", "()J") => Self::nat_runtime_max_memory,
      ("java/lang/Runtime", "totalMemory", "()J") => Self::nat_runtime_total_memory,
      ("java/lang/Runtime", "freeMemory", "()J") => Self::nat_runtime_free_memory,

      // ── sun.nio.ch.KQueue (macOS) ─────────────────────────────────
      // All seven natives are static. Layout queries return field
      // offsets / sizes of struct kevent. Mirrors HotSpot's
      // java.base/macosx/native/libnio/ch/KQueue.c.
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "keventSize", "()I") => Self::nat_k_queue_kevent_size,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "identOffset", "()I") => Self::nat_k_queue_ident_offset,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "filterOffset", "()I") => Self::nat_k_queue_filter_offset,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "flagsOffset", "()I") => Self::nat_k_queue_flags_offset,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "create", "()I") => Self::nat_k_queue_create,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "register", "(IIII)I") => Self::nat_k_queue_register,
      // ── sun.nio.ch.EPoll (Linux) ──────────────────────────────────
      // Mirrors HotSpot's java.base/linux/native/libnio/ch/EPoll.c.
      // struct epoll_event { uint32_t events; epoll_data_t data; } is
      // PACKED on x86_64 → size 12, data offset 4.
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "eventSize", "()I") => Self::nat_e_poll_event_size,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "eventsOffset", "()I") => Self::nat_e_poll_events_offset,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "dataOffset", "()I") => Self::nat_e_poll_data_offset,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "create", "()I") => Self::nat_e_poll_create,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "ctl", "(IIII)I") => Self::nat_e_poll_ctl,
      // ── sun.nio.ch.IOUtil ─────────────────────────────────────────
      // All natives static. Mirrors HotSpot
      // java.base/unix/native/libnio/ch/IOUtil.c.
      ("sun/nio/ch/IOUtil", "initIDs", "()V") => Self::nat_io_util_init_i_ds_2,
      ("sun/nio/ch/IOUtil", "setfdVal", "(Ljava/io/FileDescriptor;I)V") => Self::nat_io_util_setfd_val,
      ("sun/nio/ch/IOUtil", "fdVal", "(Ljava/io/FileDescriptor;)I") => Self::nat_io_util_fd_val,
      ("sun/nio/ch/IOUtil", "iovMax", "()I") => Self::nat_io_util_iov_max_2,
      ("sun/nio/ch/IOUtil", "writevMax", "()J") => Self::nat_io_util_writev_max_2,
      ("sun/nio/ch/IOUtil", "configureBlocking", "(Ljava/io/FileDescriptor;Z)V") => Self::nat_io_util_configure_blocking,
      ("sun/nio/ch/IOUtil", "makePipe", "(Z)J") => Self::nat_io_util_make_pipe,
      ("sun/nio/ch/IOUtil", "drain", "(I)Z") => Self::nat_io_util_drain,
      ("sun/nio/ch/IOUtil", "drain1", "(I)I") => Self::nat_io_util_drain1,
      ("sun/nio/ch/IOUtil", "fdLimit", "()I") => Self::nat_io_util_fd_limit,
      ("sun/nio/ch/IOUtil", "write1", "(IB)I") => Self::nat_io_util_write1,

      // ── sun.nio.ch.UnixDispatcher ─────────────────────────────────
      // Mirrors HotSpot
      // java.base/unix/native/libnio/ch/UnixDispatcher.c. All three
      // natives are static. `init` creates a socketpair; one fd is
      // stashed as the global `preCloseFD`, the other immediately
      // closed. `preClose0` then dup2's that fd over the target fd —
      // the standard NIO trick to atomically close-and-replace an fd
      // without closing the kernel object underneath any concurrent
      // I/O still using it.
      ("sun/nio/ch/UnixDispatcher", "init", "()V") => Self::nat_unix_dispatcher_init,
      ("sun/nio/ch/UnixDispatcher", "close0", "(Ljava/io/FileDescriptor;)V") => Self::nat_unix_dispatcher_close0,
      ("sun/nio/ch/UnixDispatcher", "preClose0", "(Ljava/io/FileDescriptor;)V") => Self::nat_unix_dispatcher_pre_close0,

      // ── java.io.UnixFileSystem ────────────────────────────────────
      // Per javap: every method here is `private native` (instance) →
      // invokevirtual → receiver on the stack. Mirrors HotSpot
      // java.base/unix/native/libjava/UnixFileSystem_md.c.
      // STUB(jni): UnixFileSystem.initIDs caches jfieldIDs in HotSpot;
      // we resolve fields by name at runtime, so this is a safe no-op.
      ("java/io/UnixFileSystem", "initIDs", "()V") => Self::nat_unix_file_system_init_i_ds,
      ("java/io/UnixFileSystem", "getBooleanAttributes0", "(Ljava/io/File;)I") => Self::nat_unix_file_system_get_boolean_attributes0,
      ("java/io/UnixFileSystem", "checkAccess0", "(Ljava/io/File;I)Z") => Self::nat_unix_file_system_check_access0,
      ("java/io/UnixFileSystem", "canonicalize0", "(Ljava/lang/String;)Ljava/lang/String;") => Self::nat_unix_file_system_canonicalize0,
      ("java/io/UnixFileSystem", "list0", "(Ljava/io/File;)[Ljava/lang/String;") => Self::nat_unix_file_system_list0,
      ("java/io/UnixFileSystem", "getLastModifiedTime0", "(Ljava/io/File;)J") => Self::nat_unix_file_system_get_last_modified_time0,
      ("java/io/UnixFileSystem", "getLength0", "(Ljava/io/File;)J") => Self::nat_unix_file_system_get_length0,
      ("java/io/UnixFileSystem", "rename0", "(Ljava/io/File;Ljava/io/File;)Z") => Self::nat_unix_file_system_rename0,
      ("java/io/UnixFileSystem", "delete0", "(Ljava/io/File;)Z") => Self::nat_unix_file_system_delete0,
      ("java/io/UnixFileSystem", "createDirectory0", "(Ljava/io/File;)Z") => Self::nat_unix_file_system_create_directory0,
      ("java/io/UnixFileSystem", "createFileExclusively0", "(Ljava/lang/String;)Z") => Self::nat_unix_file_system_create_file_exclusively0,
      ("java/io/UnixFileSystem", "setPermission0", "(Ljava/io/File;IZZ)Z") => Self::nat_unix_file_system_set_permission0,
      ("java/io/UnixFileSystem", "setLastModifiedTime0", "(Ljava/io/File;J)Z") => Self::nat_unix_file_system_set_last_modified_time0,
      ("java/io/UnixFileSystem", "setReadOnly0", "(Ljava/io/File;)Z") => Self::nat_unix_file_system_set_read_only0,
      ("java/io/UnixFileSystem", "getSpace0", "(Ljava/io/File;I)J") => Self::nat_unix_file_system_get_space0,
      // ── jdk.jfr.internal.JVM (Flight Recorder, stubbed) ───────────
      // We don't implement JFR — it's a profiler, not load-bearing
      // for Minecraft. Stubs are tuned so JVMSupport.checkAvailability
      // succeeds (isAvailable returns true) but no real recording
      // machinery runs.

      // STUB(jfr): isAvailable lies "yes" so JVMSupport.checkAvailability
      // succeeds. The downstream TypeLibrary/MetadataRepository chain
      // then runs as if JFR were live — which is what Mojang's event
      // classes (ServerTickTimeEvent.class etc.) need their <clinit>
      // to do (they call EventType.getEventType from a static field
      // initializer, which throws InternalError if JFR is "not
      // available", killing every event class load).
      //
      // The cost is that the TypeLibrary chain occasionally NPEs
      // deep inside metadata wiring. Those NPEs need to be tracked
      // down individually; cleanly disabling JFR isn't an option
      // because Mojang's event classes don't gate on availability.
      ("jdk/jfr/internal/JVM", "isAvailable", "()Z") => Self::nat_jvm_is_available,
      // STUB(jfr): void no-op — no recording machinery; calls are accepted
      // and discarded.
      ("jdk/jfr/internal/JVM", "registerNatives", "()V")
      | ("jdk/jfr/internal/JVM", "markChunkFinal", "()V")
      | ("jdk/jfr/internal/JVM", "beginRecording", "()V")
      | ("jdk/jfr/internal/JVM", "endRecording", "()V")
      | ("jdk/jfr/internal/JVM", "log", "(IILjava/lang/String;)V")
      | ("jdk/jfr/internal/JVM", "logEvent", "(I[Ljava/lang/String;Z)V")
      | ("jdk/jfr/internal/JVM", "subscribeLogLevel", "(Ljdk/jfr/internal/LogTag;I)V")
      | ("jdk/jfr/internal/JVM", "retransformClasses", "([Ljava/lang/Class;)V")
      | ("jdk/jfr/internal/JVM", "setEnabled", "(JZ)V")
      | ("jdk/jfr/internal/JVM", "setFileNotification", "(J)V")
      | ("jdk/jfr/internal/JVM", "setGlobalBufferCount", "(J)V")
      | ("jdk/jfr/internal/JVM", "setGlobalBufferSize", "(J)V")
      | ("jdk/jfr/internal/JVM", "setMemorySize", "(J)V")
      | ("jdk/jfr/internal/JVM", "setMethodSamplingPeriod", "(JJ)V")
      | ("jdk/jfr/internal/JVM", "setOutput", "(Ljava/lang/String;)V")
      | ("jdk/jfr/internal/JVM", "setForceInstrumentation", "(Z)V")
      | ("jdk/jfr/internal/JVM", "setCompressedIntegers", "(Z)V")
      | ("jdk/jfr/internal/JVM", "setStackDepth", "(I)V")
      | ("jdk/jfr/internal/JVM", "setStackTraceEnabled", "(JZ)V")
      | ("jdk/jfr/internal/JVM", "setThreadBufferSize", "(J)V")
      | ("jdk/jfr/internal/JVM", "storeMetadataDescriptor", "([B)V")
      | ("jdk/jfr/internal/JVM", "flush", "()V")
      | ("jdk/jfr/internal/JVM", "flush", "(Ljdk/jfr/internal/event/EventWriter;II)V")
      | ("jdk/jfr/internal/JVM", "setRepositoryLocation", "(Ljava/lang/String;)V")
      | ("jdk/jfr/internal/JVM", "setDumpPath", "(Ljava/lang/String;)V")
      | ("jdk/jfr/internal/JVM", "abort", "(Ljava/lang/String;)V")
      | ("jdk/jfr/internal/JVM", "emitDataLoss", "(J)V")
      | ("jdk/jfr/internal/JVM", "emitOldObjectSamples", "(JZZ)V")
      | ("jdk/jfr/internal/JVM", "exclude", "(Ljava/lang/Thread;)V")
      | ("jdk/jfr/internal/JVM", "include", "(Ljava/lang/Thread;)V")
      | ("jdk/jfr/internal/JVM", "setMiscellaneous", "(JJ)V")
      | ("jdk/jfr/internal/JVM", "uncaughtException", "(Ljava/lang/Thread;Ljava/lang/Throwable;)V")
      | ("jdk/jfr/internal/JVM", "unregisterStackFilter", "(J)V") => Self::nat_jvm_register_natives,
      // STUB(jfr): boolean returners → false ("no, I'm not recording" /
      // "no, that didn't succeed"). Mojang treats false as a graceful
      // "JFR off" signal everywhere.
      ("jdk/jfr/internal/JVM", "createJFR", "(Z)Z")
      | ("jdk/jfr/internal/JVM", "destroyJFR", "()Z")
      | ("jdk/jfr/internal/JVM", "isRecording", "()Z")
      | ("jdk/jfr/internal/JVM", "emitEvent", "(JJJ)Z")
      | ("jdk/jfr/internal/JVM", "setThreshold", "(JJ)Z")
      | ("jdk/jfr/internal/JVM", "getAllowedToDoEventRetransforms", "()Z")
      | ("jdk/jfr/internal/JVM", "addStringConstant", "(JLjava/lang/String;)Z")
      | ("jdk/jfr/internal/JVM", "isContainerized", "()Z")
      | ("jdk/jfr/internal/JVM", "isExcluded", "(Ljava/lang/Class;)Z")
      | ("jdk/jfr/internal/JVM", "isExcluded", "(Ljava/lang/Thread;)Z")
      | ("jdk/jfr/internal/JVM", "isInstrumented", "(Ljava/lang/Class;)Z")
      | ("jdk/jfr/internal/JVM", "setCutoff", "(JJ)Z")
      | ("jdk/jfr/internal/JVM", "setThrottle", "(JJJ)Z")
      | ("jdk/jfr/internal/JVM", "shouldRotateDisk", "()Z") => Self::nat_jvm_create_jfr,
      // STUB(jfr): long returners → 0 (zero ticks / zero IDs / etc.).
      ("jdk/jfr/internal/JVM", "counterTime", "()J")
      | ("jdk/jfr/internal/JVM", "getUnloadedEventClassCount", "()J")
      | ("jdk/jfr/internal/JVM", "getClassId", "(Ljava/lang/Class;)J")
      | ("jdk/jfr/internal/JVM", "getStackTraceId", "(IJ)J")
      | ("jdk/jfr/internal/JVM", "getThreadId", "(Ljava/lang/Thread;)J")
      | ("jdk/jfr/internal/JVM", "getTicksFrequency", "()J")
      | ("jdk/jfr/internal/JVM", "nanosNow", "()J")
      | ("jdk/jfr/internal/JVM", "commit", "(J)J")
      | ("jdk/jfr/internal/JVM", "getChunkStartNanos", "()J")
      | ("jdk/jfr/internal/JVM", "hostTotalMemory", "()J")
      | ("jdk/jfr/internal/JVM", "hostTotalSwapMemory", "()J")
      | ("jdk/jfr/internal/JVM", "registerStackFilter", "([Ljava/lang/String;[Ljava/lang/String;)J") => Self::nat_jvm_counter_time,
      // jdk.jfr.internal.JVM.getTypeId(Class)J
      // Mirrors HotSpot's JfrTraceId::load_raw(jc) — returns a per-Klass stable
      // monotonic id assigned at first lookup. JFR's Type.equals/hashCode are
      // keyed entirely on this id, so distinct classes MUST get distinct ids
      // or HashMap<Type, ?> collapses on collision. HotSpot uses
      // (class_id_counter << TRACE_ID_SHIFT) | EPOCH_CLEARED_BITS; we replicate
      // the shape (counter << 16, starting at 1) so ids are non-zero and
      // distinct without depending on the exact bit layout HotSpot uses.
      ("jdk/jfr/internal/JVM", "getTypeId", "(Ljava/lang/Class;)J") => Self::nat_jvm_get_type_id,
      // jdk.jfr.internal.JVM.getTypeId(String)J
      // Mirrors HotSpot's JfrType::name_to_id(type_name) — lookup of the
      // jfr-internal type-name registry. HotSpot returns -1 for unknowns,
      // but its known set is generated from metadata.xml and isn't readily
      // accessible to us. We hash the name into a stable non-zero u64; this
      // satisfies the same uniqueness/stability invariants Type.equals needs.
      ("jdk/jfr/internal/JVM", "getTypeId", "(Ljava/lang/String;)J") => Self::nat_jvm_get_type_id_2,
      // STUB(jfr): identity time-conversion factor.
      ("jdk/jfr/internal/JVM", "getTimeConversionFactor", "()D") => Self::nat_jvm_get_time_conversion_factor,
      // STUB(partial): real PID via std::process::id (correct for the
      // process-id query, even though the rest of JFR is stubbed).
      ("jdk/jfr/internal/JVM", "getPid", "()Ljava/lang/String;") => Self::nat_jvm_get_pid,
      // STUB(jfr): null reference — Mojang treats null lists as "no
      // events" and null EventWriter as "JFR off".
      ("jdk/jfr/internal/JVM", "getAllEventClasses", "()Ljava/util/List;")
      | ("jdk/jfr/internal/JVM", "getEventWriter", "()Ljdk/jfr/internal/event/EventWriter;")
      | ("jdk/jfr/internal/JVM", "newEventWriter", "()Ljdk/jfr/internal/event/EventWriter;")
      | ("jdk/jfr/internal/JVM", "getDumpPath", "()Ljava/lang/String;") => Self::nat_jvm_get_all_event_classes,
      // jdk.jfr.internal.JVM.setConfiguration(Class, EventConfiguration)Z
      // Mirrors HotSpot's JfrJavaSupport::set_configuration which stores the
      // configuration object on the Klass via a per-Klass field. Without this
      // store-and-load round-trip, MetadataRepository.register() registers an
      // event but a later getEventType() can't retrieve the configuration and
      // throws "Event class X is not registered". We use a side-table keyed
      // by the Class mirror ref since we don't have a Klass extension field.
      ("jdk/jfr/internal/JVM", "setConfiguration", "(Ljava/lang/Class;Ljdk/jfr/internal/event/EventConfiguration;)Z") => Self::nat_jvm_set_configuration,
      // jdk.jfr.internal.JVM.getConfiguration(Class)Ljava/lang/Object
      // Counterpart to setConfiguration above.
      ("jdk/jfr/internal/JVM", "getConfiguration", "(Ljava/lang/Class;)Ljava/lang/Object;") => Self::nat_jvm_get_configuration,

      // ── jdk.internal.misc.Unsafe ────
      // All entries here are instance natives (`public native` /
      // `private native`).
      ("jdk/internal/misc/Unsafe", "fullFence", "()V")
      | ("jdk/internal/misc/Unsafe", "storeFence", "()V")
      | ("jdk/internal/misc/Unsafe", "loadFence", "()V") => Self::nat_unsafe_full_fence,
      ("jdk/internal/misc/Unsafe", "arrayBaseOffset0", "(Ljava/lang/Class;)I") => Self::nat_unsafe_array_base_offset0,
      ("jdk/internal/misc/Unsafe", "arrayIndexScale0", "(Ljava/lang/Class;)I") => Self::nat_unsafe_array_index_scale0,
      ("jdk/internal/misc/Unsafe", "allocateInstance",
       "(Ljava/lang/Class;)Ljava/lang/Object;") => Self::nat_unsafe_allocate_instance,

      // ── Field-offset queries (instance natives) ───────────────────
      ("jdk/internal/misc/Unsafe", "objectFieldOffset0",
       "(Ljava/lang/reflect/Field;)J") => Self::nat_unsafe_object_field_offset0,
      ("jdk/internal/misc/Unsafe", "objectFieldOffset1",
       "(Ljava/lang/Class;Ljava/lang/String;)J") => Self::nat_unsafe_object_field_offset1,
      ("jdk/internal/misc/Unsafe", "staticFieldOffset0",
       "(Ljava/lang/reflect/Field;)J") => Self::nat_unsafe_static_field_offset0,
      ("jdk/internal/misc/Unsafe", "staticFieldBase0",
       "(Ljava/lang/reflect/Field;)Ljava/lang/Object;") => Self::nat_unsafe_static_field_base0,

      // ── Native memory ─────────────────────────────────────────────
      ("jdk/internal/misc/Unsafe", "allocateMemory0", "(J)J") => Self::nat_unsafe_allocate_memory0,
      ("jdk/internal/misc/Unsafe", "freeMemory0", "(J)V") => Self::nat_unsafe_free_memory0,

      // ── Typed accessors via UnsafeTarget helper ───────────────────
      // Every entry: pop receiver + (Object obj, long offset, [val]),
      // resolve the target once, dispatch via read_unsafe_target /
      // write_unsafe_target. NativeMemory case handled inline because
      // the C-level pointer type varies per accessor.
      ("jdk/internal/misc/Unsafe", "getInt", "(Ljava/lang/Object;J)I")
      | ("jdk/internal/misc/Unsafe", "getIntVolatile", "(Ljava/lang/Object;J)I") => Self::nat_unsafe_get_int,
      ("jdk/internal/misc/Unsafe", "getLong", "(Ljava/lang/Object;J)J") => Self::nat_unsafe_get_long,
      ("jdk/internal/misc/Unsafe", "putInt", "(Ljava/lang/Object;JI)V")
      | ("jdk/internal/misc/Unsafe", "putIntVolatile", "(Ljava/lang/Object;JI)V") => Self::nat_unsafe_put_int,
      ("jdk/internal/misc/Unsafe", "putLong", "(Ljava/lang/Object;JJ)V")
      | ("jdk/internal/misc/Unsafe", "putLongVolatile", "(Ljava/lang/Object;JJ)V") => Self::nat_unsafe_put_long,
      ("jdk/internal/misc/Unsafe", "getLongVolatile", "(Ljava/lang/Object;J)J") => Self::nat_unsafe_get_long_volatile,
      ("jdk/internal/misc/Unsafe", "getBoolean", "(Ljava/lang/Object;J)Z")
      | ("jdk/internal/misc/Unsafe", "getBooleanVolatile", "(Ljava/lang/Object;J)Z") => Self::nat_unsafe_get_boolean,
      ("jdk/internal/misc/Unsafe", "putBoolean", "(Ljava/lang/Object;JZ)V")
      | ("jdk/internal/misc/Unsafe", "putBooleanVolatile", "(Ljava/lang/Object;JZ)V") => Self::nat_unsafe_put_boolean,
      ("jdk/internal/misc/Unsafe", "getFloat", "(Ljava/lang/Object;J)F")
      | ("jdk/internal/misc/Unsafe", "getFloatVolatile", "(Ljava/lang/Object;J)F") => Self::nat_unsafe_get_float,
      ("jdk/internal/misc/Unsafe", "putFloat", "(Ljava/lang/Object;JF)V")
      | ("jdk/internal/misc/Unsafe", "putFloatVolatile", "(Ljava/lang/Object;JF)V") => Self::nat_unsafe_put_float,
      ("jdk/internal/misc/Unsafe", "getDouble", "(Ljava/lang/Object;J)D") | ("jdk/internal/misc/Unsafe", "getDoubleVolatile", "(Ljava/lang/Object;J)D") => Self::nat_unsafe_get_double,
      ("jdk/internal/misc/Unsafe", "putDouble", "(Ljava/lang/Object;JD)V") | ("jdk/internal/misc/Unsafe", "putDoubleVolatile", "(Ljava/lang/Object;JD)V") => Self::nat_unsafe_put_double,
      ("jdk/internal/misc/Unsafe", "getReference", "(Ljava/lang/Object;J)Ljava/lang/Object;")
      | ("jdk/internal/misc/Unsafe", "getReferenceVolatile", "(Ljava/lang/Object;J)Ljava/lang/Object;")
      | ("jdk/internal/misc/Unsafe", "getReferenceAcquire", "(Ljava/lang/Object;J)Ljava/lang/Object;") => Self::nat_unsafe_get_reference,
      ("jdk/internal/misc/Unsafe", "putReference", "(Ljava/lang/Object;JLjava/lang/Object;)V")
      | ("jdk/internal/misc/Unsafe", "putReferenceVolatile", "(Ljava/lang/Object;JLjava/lang/Object;)V")
      | ("jdk/internal/misc/Unsafe", "putReferenceRelease", "(Ljava/lang/Object;JLjava/lang/Object;)V") => Self::nat_unsafe_put_reference,

      ("jdk/internal/misc/Unsafe", "copySwapMemory0",
       "(Ljava/lang/Object;JLjava/lang/Object;JJJ)V") => Self::nat_unsafe_copy_swap_memory0,

      // ── byte / char / short Unsafe accessors (array + native) ────
      // No Class-mirror branch needed — the JDK never uses these
      // typed accessors against a static field via Class<?> base.
      ("jdk/internal/misc/Unsafe", "getByte", "(Ljava/lang/Object;J)B")
      | ("jdk/internal/misc/Unsafe", "getByteVolatile", "(Ljava/lang/Object;J)B") => Self::nat_unsafe_get_byte,
      ("jdk/internal/misc/Unsafe", "putByte", "(Ljava/lang/Object;JB)V")
      | ("jdk/internal/misc/Unsafe", "putByteVolatile", "(Ljava/lang/Object;JB)V") => Self::nat_unsafe_put_byte,
      ("jdk/internal/misc/Unsafe", "getChar", "(Ljava/lang/Object;J)C")
      | ("jdk/internal/misc/Unsafe", "getCharVolatile", "(Ljava/lang/Object;J)C") => Self::nat_unsafe_get_char,
      ("jdk/internal/misc/Unsafe", "putChar", "(Ljava/lang/Object;JC)V")
      | ("jdk/internal/misc/Unsafe", "putCharVolatile", "(Ljava/lang/Object;JC)V") => Self::nat_unsafe_put_char,
      ("jdk/internal/misc/Unsafe", "getShort", "(Ljava/lang/Object;J)S")
      | ("jdk/internal/misc/Unsafe", "getShortVolatile", "(Ljava/lang/Object;J)S") => Self::nat_unsafe_get_short,
      ("jdk/internal/misc/Unsafe", "getShortUnaligned", "(Ljava/lang/Object;JZ)S") => Self::nat_unsafe_get_short_unaligned,
      ("jdk/internal/misc/Unsafe", "putShort", "(Ljava/lang/Object;JS)V")
      | ("jdk/internal/misc/Unsafe", "putShortVolatile", "(Ljava/lang/Object;JS)V") => Self::nat_unsafe_put_short,

      // ── park / unpark / class-init helpers ────────────────────────
      ("jdk/internal/misc/Unsafe", "park", "(ZJ)V") => Self::nat_unsafe_park,
      ("jdk/internal/misc/Unsafe", "unpark", "(Ljava/lang/Object;)V") => Self::nat_unsafe_unpark,
      ("jdk/internal/misc/Unsafe", "ensureClassInitialized0", "(Ljava/lang/Class;)V") => Self::nat_unsafe_ensure_class_initialized0,
      ("jdk/internal/misc/Unsafe", "throwException", "(Ljava/lang/Throwable;)V") => Self::nat_unsafe_throw_exception,
      ("jdk/internal/misc/Unsafe", "shouldBeInitialized0", "(Ljava/lang/Class;)Z") => Self::nat_unsafe_should_be_initialized0,
      ("jdk/internal/misc/Unsafe", "copyMemory0",
       "(Ljava/lang/Object;JLjava/lang/Object;JJ)V") => Self::nat_unsafe_copy_memory0,
      ("jdk/internal/misc/Unsafe", "setMemory0",
       "(Ljava/lang/Object;JJB)V") => Self::nat_unsafe_set_memory0,

      // ── CAS / compare-and-exchange (instance natives) ─────────────
      // All take (Object obj, long offset, T expected, T new). The
      // dispatcher already cas_locks; we replicate the same critical
      // section. Class-mirror dispatch routes static-field CAS, in
      // line with the get/put pattern fixed in 8f76e86.
      ("jdk/internal/misc/Unsafe", "compareAndSetInt",
       "(Ljava/lang/Object;JII)Z") => Self::nat_unsafe_compare_and_set_int,
      ("jdk/internal/misc/Unsafe", "compareAndExchangeInt",
       "(Ljava/lang/Object;JII)I") => Self::nat_unsafe_compare_and_exchange_int,
      ("jdk/internal/misc/Unsafe", "compareAndExchangeLong",
       "(Ljava/lang/Object;JJJ)J") => Self::nat_unsafe_compare_and_exchange_long,
      ("jdk/internal/misc/Unsafe", "compareAndExchangeReference",
       "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;") => Self::nat_unsafe_compare_and_exchange_reference,
      ("jdk/internal/misc/Unsafe", "compareAndSetReference",
       "(Ljava/lang/Object;JLjava/lang/Object;Ljava/lang/Object;)Z") => Self::nat_unsafe_compare_and_set_reference,
      ("jdk/internal/misc/Unsafe", "compareAndSetLong",
       "(Ljava/lang/Object;JJJ)Z") => Self::nat_unsafe_compare_and_set_long,

      ("java/io/UnixFileSystem", "getNameMax0", "(Ljava/lang/String;)J") => Self::nat_unix_file_system_get_name_max0,

      // ── sun.nio.ch.EventFD (Linux) — HotSpot EventFD.c ────────────
      // EPollSelectorImpl's wakeup mechanism (replaces the BSD pipe).
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EventFD", "eventfd0", "()I") => Self::nat_event_fd_eventfd0,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EventFD", "set0", "(I)I") => Self::nat_event_fd_set0,
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/EPoll", "wait", "(IJII)I") => Self::nat_e_poll_wait,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/ch/KQueue", "poll", "(IJIJ)I") => Self::nat_k_queue_poll,
      (_, "registerNatives", "()V") => Self::nat_register_natives,
      ("sun/management/VMManagementImpl", "getVersion0", "()Ljava/lang/String;") => Self::nat_vm_management_get_version0,
      ("sun/management/VMManagementImpl", "initOptionalSupportFields", "()V") => Self::nat_vm_management_init_optional_support_fields,
      ("sun/management/VMManagementImpl", "getStartupTime", "()J") => Self::nat_vm_management_get_startup_time,
      ("sun/management/VMManagementImpl", "getVmArguments0", "()[Ljava/lang/String;") => Self::nat_vm_management_get_vm_arguments0,
      ("sun/management/VMManagementImpl", "getTotalClassCount", "()J") | ("sun/management/VMManagementImpl", "getUnloadedClassCount", "()J") | ("sun/management/VMManagementImpl", "getTotalThreadCount", "()J") | ("sun/management/VMManagementImpl", "getUptime0", "()J") | ("sun/management/VMManagementImpl", "getTotalCompileTime", "()J") => Self::nat_vm_management_long_zero,
      ("sun/management/VMManagementImpl", "getLiveThreadCount", "()I") | ("sun/management/VMManagementImpl", "getPeakThreadCount", "()I") | ("sun/management/VMManagementImpl", "getDaemonThreadCount", "()I") | ("sun/management/VMManagementImpl", "getAvailableProcessors", "()I") => Self::nat_vm_management_int_one,
      ("sun/management/VMManagementImpl", "isThreadCpuTimeEnabled", "()Z") | ("sun/management/VMManagementImpl", "isThreadAllocatedMemoryEnabled", "()Z") => Self::nat_vm_management_thread_attr_enabled,
      ("sun/management/VMManagementImpl", "isThreadContentionMonitoringEnabled", "()Z") => Self::nat_vm_management_is_thread_contention_monitoring_enabled,
      ("sun/management/VMManagementImpl", _, _) => Self::nat_vm_management_impl,
      (_, "platformProperties", _) => Self::nat_platform_properties,
      ("jdk/internal/util/SystemProps$Raw", "vmProperties", "()[Ljava/lang/String;") => Self::nat_system_props_raw_vm_properties,
      ("java/lang/Object", "hashCode", "()I") => Self::nat_object_hash_code,
      (_, "getClass", _) => Self::nat_get_class,
      ("java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V") => Self::nat_system_arraycopy,
      (_, "floatToRawIntBits", _) => Self::nat_float_to_raw_int_bits,
      ("java/lang/Float", "intBitsToFloat", "(I)F") => Self::nat_float_int_bits_to_float,
      (_, "floatToIntBits", _) => Self::nat_float_to_int_bits,
      (_, "doubleToRawLongBits", _) => Self::nat_double_to_raw_long_bits,
      (_, "doubleToLongBits", _) => Self::nat_double_to_long_bits,
      (_, "fillInStackTrace", _) => Self::nat_fill_in_stack_trace,
      ("java/lang/StackTraceElement", "initStackTraceElement", _) => Self::nat_init_stack_trace_element,
      ("java/lang/StackTraceElement", "initStackTraceElements", _) => Self::nat_stack_trace_element_init_stack_trace_elements,
      (_, "initialize", _) => Self::nat_initialize,
      // java/lang/Runtime.gc() — System.gc() routes here. Force a full
      // stop-the-world collection synchronously (HotSpot honors an explicit
      // System.gc() as a real collection). This is also the deterministic hook
      // tests use to fire a GC at an exact program point.
      ("java/lang/Runtime", "gc", "()V") => Self::nat_runtime_gc,
      // HotSpot ScopedMemoryAccess_closeScope: handshake all threads; any
      // inside a @Scoped access to `session` gets `error` as an async exception.
      ("jdk/internal/misc/ScopedMemoryAccess", "closeScope0",
       "(Ljdk/internal/foreign/MemorySessionImpl;Ljdk/internal/misc/ScopedMemoryAccess$ScopedAccessError;)V") => Self::nat_scoped_memory_access_close_scope0,
      ("jdk/internal/misc/CDS", "getCDSConfigStatus", "()I") => Self::nat_cds_get_cds_config_status,
      ("jdk/internal/misc/CDS", "initializeFromArchive", "(Ljava/lang/Class;)V") => Self::nat_cds_initialize_from_archive,
      ("jdk/internal/misc/CDS", "getRandomSeedForDumping", "()J") => Self::nat_cds_get_random_seed_for_dumping,
      ("java/lang/Thread", "getNextThreadIdOffset", "()J") => Self::nat_thread_get_next_thread_id_offset,
      ("java/lang/System", "setIn0", "(Ljava/io/InputStream;)V") => Self::nat_system_set_in0,
      ("java/lang/System", "setOut0", "(Ljava/io/PrintStream;)V") => Self::nat_system_set_out0,
      ("java/lang/System", "setErr0", "(Ljava/io/PrintStream;)V") => Self::nat_system_set_err0,
      ("java/lang/Object", "clone", "()Ljava/lang/Object;") => Self::nat_object_clone,
      ("jdk/internal/misc/Signal", "findSignal0", "(Ljava/lang/String;)I") => Self::nat_signal_find_signal0,
      ("jdk/internal/misc/Signal", "handle0", "(IJ)J") => Self::nat_signal_handle0,
      ("java/util/TimeZone", "getSystemTimeZoneID", "(Ljava/lang/String;)Ljava/lang/String;") => Self::nat_time_zone_get_system_time_zone_id,
      ("java/util/TimeZone", "getSystemGMTOffsetID", "()Ljava/lang/String;") => Self::nat_time_zone_get_system_gmt_offset_id,
      ("jdk/internal/misc/PreviewFeatures", "isPreviewEnabled", "()Z") => Self::nat_preview_features_is_preview_enabled,
      // Most-recent user-defined class loader on the call stack (ObjectInputStream
      // uses it to resolve classes during readObject). HotSpot walks the stack for
      // the first frame whose class was defined by a non-bootstrap loader. In
      // JVMCraft virtually all classes use the bootstrap loader, so null (= boot)
      // is the correct answer for the common case; a custom-loader-defined class
      // higher on the stack is the rare exception we don't model here.
      ("jdk/internal/misc/VM", "latestUserDefinedLoader0", "()Ljava/lang/ClassLoader;") => Self::nat_vm_latest_user_defined_loader0,
      ("jdk/internal/misc/VM", "getNanoTimeAdjustment", "(J)J") => Self::nat_vm_get_nano_time_adjustment,
      ("jdk/internal/vm/ForeignLinkerSupport", "isSupported0", "()Z") => Self::nat_foreign_linker_support_is_supported0,
      #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
      #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
      ("jdk/internal/foreign/abi/NativeEntryPoint", "makeDowncallStub",
       "(Ljava/lang/invoke/MethodType;Ljdk/internal/foreign/abi/ABIDescriptor;[Ljdk/internal/foreign/abi/VMStorage;[Ljdk/internal/foreign/abi/VMStorage;ZIZ)J") => Self::nat_native_entry_point_make_downcall_stub,
      #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
      #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
      ("jdk/internal/foreign/abi/NativeEntryPoint", "freeDowncallStub0", "(J)Z") => Self::nat_native_entry_point_free_downcall_stub0,
      ("jdk/internal/loader/RawNativeLibraries", "load0",
       "(Ljdk/internal/loader/RawNativeLibraries$RawNativeLibraryImpl;Ljava/lang/String;)Z") => Self::nat_raw_native_libraries_load0,
      ("jdk/internal/loader/RawNativeLibraries", "unload0", "(Ljava/lang/String;J)V") => Self::nat_raw_native_libraries_unload0,
      ("jdk/internal/loader/NativeLibrary", "findEntry0", "(JLjava/lang/String;)J") |
      ("jdk/internal/loader/RawNativeLibraries$RawNativeLibraryImpl", "findEntry0", "(JLjava/lang/String;)J") => Self::nat_native_library_find_entry0,
      ("sun/management/MemoryImpl", "getMemoryUsage0", "(Z)Ljava/lang/management/MemoryUsage;") => Self::nat_memory_impl_get_memory_usage0,
      ("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;") => Self::nat_thread_current_thread,
      ("java/security/AccessController", "isPrivileged", "()Z") => Self::nat_access_controller_is_privileged,
      (
        "java/security/AccessController",
        "getStackAccessControlContext",
        "()Ljava/security/AccessControlContext;",
      ) => Self::nat_access_controller_get_stack_access_control_context,
      ("java/lang/Thread", "currentCarrierThread", "()Ljava/lang/Thread;") => Self::nat_thread_current_carrier_thread,
      ("java/lang/Thread", "scopedValueCache", "()[Ljava/lang/Object;") => Self::nat_thread_scoped_value_cache,
      ("java/lang/Thread", "setScopedValueCache", "([Ljava/lang/Object;)V") => Self::nat_thread_set_scoped_value_cache,
      ("java/lang/Thread", "findScopedValueBindings", "()Ljava/lang/Object;") => Self::nat_thread_find_scoped_value_bindings,
      ("java/lang/Thread", "ensureMaterializedForStackWalk", "(Ljava/lang/Object;)V") => Self::nat_thread_ensure_materialized_for_stack_walk,
      ("java/lang/Thread", "setPriority0", "(I)V") => Self::nat_thread_set_priority0,
      ("java/lang/Thread", "setNativeName", "(Ljava/lang/String;)V") => Self::nat_thread_set_native_name,
      ("java/lang/Thread", "start0", "()V") => Self::nat_thread_start0,
      ("java/lang/Thread", "holdsLock", "(Ljava/lang/Object;)Z") => Self::nat_thread_holds_lock,
      // Static native Thread[] getThreads() — snapshot of live threads. We don't
      // track a full live-thread set here; return an array with just the current
      // thread (enough for ThreadGroup.enumerate's count/copy logic to not crash).
      ("java/lang/Thread", "dumpThreads", "([Ljava/lang/Thread;)[[Ljava/lang/StackTraceElement;") => Self::nat_thread_dump_threads,
      ("java/lang/Thread", "getStackTrace0", "()Ljava/lang/Object;") => Self::nat_thread_get_stack_trace0,
      ("java/lang/Thread", "getThreads", "()[Ljava/lang/Thread;") => Self::nat_thread_get_threads,
      // getExtendedNPEMessage(): the helpful "because x.y is null" detail HotSpot
      // synthesizes from bytecode analysis. Optional — returning null yields the
      // plain NPE message, which is valid behavior.
      ("java/lang/NullPointerException", "getExtendedNPEMessage", "()Ljava/lang/String;") => Self::nat_null_pointer_exception_get_extended_npe_message,
      ("java/lang/Thread", "clearInterruptEvent", "()V") => Self::nat_thread_clear_interrupt_event,
      ("java/lang/Thread", "interrupt0", "()V") => Self::nat_thread_interrupt0,
      ("java/lang/Thread", "yield0", "()V") => Self::nat_thread_yield0,
      ("java/lang/Thread", "sleepNanos0", "(J)V") => Self::nat_thread_sleep_nanos0,
      ("java/lang/ref/Finalizer", "reportComplete", "(Ljava/lang/Object;)V") => Self::nat_finalizer_report_complete,
      ("java/lang/ref/Finalizer", "isFinalizationEnabled", "()Z") => Self::nat_finalizer_is_finalization_enabled,
      ("java/lang/Object", "notifyAll", "()V") => Self::nat_object_notify_all,
      ("java/lang/Object", "notify", "()V") => Self::nat_object_notify,
      ("java/lang/Object", "wait0", "(J)V") => Self::nat_object_wait0,
      (
        "jdk/internal/loader/BootLoader",
        "setBootLoaderUnnamedModule0",
        "(Ljava/lang/Module;)V",
      ) => Self::nat_boot_loader_set_boot_loader_unnamed_module0,
      (
        "jdk/internal/loader/BootLoader",
        "getSystemPackageLocation",
        "(Ljava/lang/String;)Ljava/lang/String;",
      ) => Self::nat_boot_loader_get_system_package_location,
      ("java/lang/System", "mapLibraryName", "(Ljava/lang/String;)Ljava/lang/String;") => Self::nat_system_map_library_name,
      ("java/lang/System", "nanoTime", "()J") => Self::nat_system_nano_time,
      (
        "jdk/internal/loader/NativeLibraries",
        "findBuiltinLib",
        "(Ljava/lang/String;)Ljava/lang/String;",
      ) => Self::nat_native_libraries_find_builtin_lib,
      // HotSpot: jvm.cpp JVM_GetClassContext — returns Class[] of caller stack
      ("java/lang/SecurityManager", "getClassContext", "()[Ljava/lang/Class;") |
      ("org/apache/logging/log4j/util/PrivateSecurityManagerStackTraceUtil$PrivateSecurityManager", "getClassContext", "()[Ljava/lang/Class;") => Self::nat_security_manager_get_class_context,
      // JNA native version/checksum — called during Native.<clinit> for debug logging
      // JNA natives — fallback implementations when libjnidispatch isn't loaded.
      // These match the values the real native library would return.
      ("com/sun/jna/Native", "getNativeVersion", "()Ljava/lang/String;") => Self::nat_native_get_native_version,
      ("com/sun/jna/Native", "getAPIChecksum", "()Ljava/lang/String;") => Self::nat_native_get_api_checksum,
      ("com/sun/jna/Native", "sizeof", "(I)I") => Self::nat_native_sizeof,
      ("com/sun/jna/Native", "initIDs", "()V") => Self::nat_native_init_i_ds,
      ("com/sun/jna/Native", "getLastError", "()I") => Self::nat_native_get_last_error,
      ("com/sun/jna/Native", "setLastError", "(I)V") => Self::nat_native_set_last_error,
      ("com/sun/jna/Native", "open", "(Ljava/lang/String;I)J") => Self::nat_native_open,
      ("com/sun/jna/Native", "close", "(J)V") => Self::nat_native_close,
      ("com/sun/jna/Native", "findSymbol", "(JLjava/lang/String;)J") => Self::nat_native_find_symbol,
      // JNA invoke* — the core FFI dispatch. Args are pre-marshalled native values in Object[].
      ("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I") |
      ("com/sun/jna/Native", "invokeLong", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J") |
      ("com/sun/jna/Native", "invokeVoid", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)V") |
      ("com/sun/jna/Native", "invokePointer", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J") => Self::nat_native_invoke_int,
      ("com/sun/jna/Native", "ffi_prep_cif", "(IIJJ)J") => Self::nat_native_ffi_prep_cif,
      ("com/sun/jna/Native", "ffi_call", "(JJJJ)V") => Self::nat_native_ffi_call,
      ("com/sun/jna/Native", "malloc", "(J)J") => Self::nat_native_malloc,
      ("com/sun/jna/Native", "free", "(J)V") => Self::nat_native_free,
      ("com/sun/jna/Native", "setMemory", "(Lcom/sun/jna/Pointer;JJJb)V") |
      ("com/sun/jna/Native", "setMemory", "(Lcom/sun/jna/Pointer;JJJB)V") => Self::nat_native_set_memory,
      ("com/sun/jna/Native", "getInt", "(Lcom/sun/jna/Pointer;JJ)I") => Self::nat_native_get_int,
      ("com/sun/jna/Native", "getLong", "(Lcom/sun/jna/Pointer;JJ)J") => Self::nat_native_get_long,
      ("com/sun/jna/Native", "setInt", "(Lcom/sun/jna/Pointer;JJI)V") => Self::nat_native_set_int,
      ("com/sun/jna/Native", "setLong", "(Lcom/sun/jna/Pointer;JJJ)V") => Self::nat_native_set_long,
      ("com/sun/jna/Native", "setPointer", "(Lcom/sun/jna/Pointer;JJJ)V") => Self::nat_native_set_pointer,
      ("com/sun/jna/Native", "_getPointer", "(J)J") => Self::nat_native_get_pointer,
      ("com/sun/jna/Native", "write", "(Lcom/sun/jna/Pointer;JJ[BII)V") => Self::nat_native_write,
      ("com/sun/jna/Native", "setByte", "(Lcom/sun/jna/Pointer;JJB)V") => Self::nat_native_set_byte,
      ("com/sun/jna/Native", "getByte", "(Lcom/sun/jna/Pointer;JJ)B") => Self::nat_native_get_byte,
      ("com/sun/jna/Native", "getStringBytes", "(Lcom/sun/jna/Pointer;JJ)[B") => Self::nat_native_get_string_bytes,
      ("com/sun/jna/Native", "read", "(Lcom/sun/jna/Pointer;JJ[BII)V") => Self::nat_native_read,
      ("com/sun/jna/Native", "ffi_prep_closure", "(JLcom/sun/jna/Native$ffi_callback;)J") => Self::nat_native_ffi_prep_closure,
      ("com/sun/jna/Native", "ffi_free_closure", "(J)V") => Self::nat_native_ffi_free_closure,
      ("com/sun/jna/Native", "initialize_ffi_type", "(J)I") => Self::nat_native_initialize_ffi_type,
      (
        "java/security/AccessController",
        "ensureMaterializedForStackWalk",
        "(Ljava/lang/Object;)V",
      ) => Self::nat_access_controller_ensure_materialized_for_stack_walk,
      (
        "java/security/AccessController",
        "getProtectionDomain",
        "(Ljava/lang/Class;)Ljava/security/ProtectionDomain;",
      ) => Self::nat_access_controller_get_protection_domain,
      ("java/lang/Shutdown", "beforeHalt", "()V") => Self::nat_shutdown_before_halt,
      ("java/lang/Shutdown", "halt0", "(I)V") => Self::nat_shutdown_halt0,
      // HotSpot: JVM_IsContinuationsSupported — false on VMs without loom
      // continuations (Zero/minimal); virtual threads then use carrier threads.
      ("jdk/internal/vm/ContinuationSupport", "isSupported0", "()Z") => Self::nat_continuation_support_is_supported0,
      // HotSpot: UnixNativeDispatcher.c — realpath(3), static native
      ("sun/nio/fs/UnixNativeDispatcher", "realpath0", "(J)[B") => Self::nat_unix_native_dispatcher_realpath0,
      ("java/lang/ProcessEnvironment", "environ", "()[[B") => Self::nat_process_environment_environ,
      ("sun/nio/fs/UnixNativeDispatcher", "init", "()I") => Self::nat_unix_native_dispatcher_init,
      ("sun/nio/fs/UnixNativeDispatcher", "getcwd", "()[B") => Self::nat_unix_native_dispatcher_getcwd,
      ("java/lang/System", "identityHashCode", "(Ljava/lang/Object;)I") => Self::nat_system_identity_hash_code,
      ("sun/nio/fs/UnixNativeDispatcher", "stat0", "(JLsun/nio/fs/UnixFileAttributes;)I") => Self::nat_unix_native_dispatcher_stat0,
      (
        "jdk/internal/loader/NativeLibraries",
        "load",
        "(Ljdk/internal/loader/NativeLibraries$NativeLibraryImpl;Ljava/lang/String;ZZ)Z",
      ) => Self::nat_native_libraries_load,
      (
        "jdk/internal/jimage/NativeImageBuffer",
        "getNativeMap",
        "(Ljava/lang/String;)Ljava/nio/ByteBuffer;",
      ) => Self::nat_native_image_buffer_get_native_map,
      // HotSpot: UnixNativeDispatcher.c Java_sun_nio_fs_UnixNativeDispatcher_statvfs0
      ("sun/nio/fs/UnixNativeDispatcher", "statvfs0", "(JLsun/nio/fs/UnixFileStoreAttributes;)V") => Self::nat_unix_native_dispatcher_statvfs0,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/fs/BsdNativeDispatcher", "initIDs", "()V") => Self::nat_bsd_native_dispatcher_init_i_ds,
      // HotSpot: BsdNativeDispatcher.c — getfsstat/fsstatEntry/endfsstat
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/fs/BsdNativeDispatcher", "getfsstat", "()J") => Self::nat_bsd_native_dispatcher_getfsstat,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/fs/BsdNativeDispatcher", "fsstatEntry", "(JLsun/nio/fs/UnixMountEntry;)I") => Self::nat_bsd_native_dispatcher_fsstat_entry,
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/fs/BsdNativeDispatcher", "endfsstat", "(J)V") => Self::nat_bsd_native_dispatcher_endfsstat,
      // HotSpot: BsdNativeDispatcher.c Java_sun_nio_fs_BsdNativeDispatcher_getmntonname0
      #[cfg(target_os = "macos")]
      #[cfg(target_os = "macos")]
      ("sun/nio/fs/BsdNativeDispatcher", "getmntonname0", "(J)[B") => Self::nat_bsd_native_dispatcher_getmntonname0,
      // ── sun.nio.fs.LinuxNativeDispatcher (Linux) — LinuxNativeDispatcher.c
      // setmntent/getmntent_r/endmntent over /etc/mtab for FileStore APIs.
      #[cfg(target_os = "linux")]
      ("sun/nio/fs/LinuxNativeDispatcher", "setmntent0", "(JJ)J") => Self::nat_linux_native_dispatcher_setmntent0,
      #[cfg(target_os = "linux")]
      ("sun/nio/fs/LinuxNativeDispatcher", "getmntent0", "(JLsun/nio/fs/UnixMountEntry;JI)I") => Self::nat_linux_native_dispatcher_getmntent0,
      #[cfg(target_os = "linux")]
      ("sun/nio/fs/LinuxNativeDispatcher", "endmntent", "(J)V") => Self::nat_linux_native_dispatcher_endmntent,
      // UnixNativeDispatcher.c rewind/getlinelen (declared on the Unix base
      // class; the resolver reports the subclass, e.g. LinuxNativeDispatcher).
      (_, "rewind", "(J)V") if class_name.ends_with("NativeDispatcher") => Self::nat_rewind,
      (_, "getlinelen", "(J)I") if class_name.ends_with("NativeDispatcher") => Self::nat_getlinelen,
      ("sun/nio/fs/UnixNativeDispatcher", "open0", "(JII)I") => Self::nat_unix_native_dispatcher_open0,
      ("sun/nio/fs/UnixNativeDispatcher", "opendir0", "(J)J") => Self::nat_unix_native_dispatcher_opendir0,
      ("sun/nio/fs/UnixNativeDispatcher", "closedir", "(J)V") => Self::nat_unix_native_dispatcher_closedir,
      ("sun/nio/fs/UnixNativeDispatcher", "readdir0", "(J)[B") => Self::nat_unix_native_dispatcher_readdir0,
      ("sun/nio/fs/UnixNativeDispatcher", "strerror", "(I)[B") => Self::nat_unix_native_dispatcher_strerror,
      // HotSpot: UnixNativeDispatcher.c — lstat0, fstat0
      ("sun/nio/fs/UnixNativeDispatcher", "lstat0", "(JLsun/nio/fs/UnixFileAttributes;)V") => Self::nat_unix_native_dispatcher_lstat0,
      ("sun/nio/fs/UnixNativeDispatcher", "fstat0", "(ILsun/nio/fs/UnixFileAttributes;)V") => Self::nat_unix_native_dispatcher_fstat0,
      // HotSpot: UnixNativeDispatcher.c — close0, read0, write0
      ("sun/nio/fs/UnixNativeDispatcher", "close0", "(I)V") => Self::nat_unix_native_dispatcher_close0,
      ("sun/nio/fs/UnixNativeDispatcher", "read0", "(IJI)I") => Self::nat_unix_native_dispatcher_read0,
      ("sun/nio/fs/UnixNativeDispatcher", "write0", "(IJI)I") => Self::nat_unix_native_dispatcher_write0,
      // HotSpot: UnixNativeDispatcher.c — mkdir0, rmdir0, unlink0, access0
      ("sun/nio/fs/UnixNativeDispatcher", "mkdir0", "(JI)V") => Self::nat_unix_native_dispatcher_mkdir0,
      ("sun/nio/fs/UnixNativeDispatcher", "rmdir0", "(J)V") => Self::nat_unix_native_dispatcher_rmdir0,
      ("sun/nio/fs/UnixNativeDispatcher", "unlink0", "(J)V") => Self::nat_unix_native_dispatcher_unlink0,
      ("sun/nio/fs/UnixNativeDispatcher", "access0", "(JI)I") => Self::nat_unix_native_dispatcher_access0,
      // HotSpot: UnixNativeDispatcher.c — rename0, link0, symlink0, chmod0, chown0, dup, fchmod0, utimes0, futimens0
      ("sun/nio/fs/UnixNativeDispatcher", "rename0", "(JJ)V") => Self::nat_unix_native_dispatcher_rename0,
      ("sun/nio/fs/UnixNativeDispatcher", "link0", "(JJ)V") => Self::nat_unix_native_dispatcher_link0,
      ("sun/nio/fs/UnixNativeDispatcher", "symlink0", "(JJ)V") => Self::nat_unix_native_dispatcher_symlink0,
      ("sun/nio/fs/UnixNativeDispatcher", "chmod0", "(JI)V") => Self::nat_unix_native_dispatcher_chmod0,
      ("sun/nio/fs/UnixNativeDispatcher", "fchmod0", "(II)V") => Self::nat_unix_native_dispatcher_fchmod0,
      ("sun/nio/fs/UnixNativeDispatcher", "chown0", "(JII)V") => Self::nat_unix_native_dispatcher_chown0,
      ("sun/nio/fs/UnixNativeDispatcher", "lchown0", "(JII)V") => Self::nat_unix_native_dispatcher_lchown0,
      ("sun/nio/fs/UnixNativeDispatcher", "fchown0", "(III)V") => Self::nat_unix_native_dispatcher_fchown0,
      ("sun/nio/fs/UnixNativeDispatcher", "dup", "(I)I") => Self::nat_unix_native_dispatcher_dup,
      ("sun/nio/fs/UnixNativeDispatcher", "utimes0", "(JJJ)V") => Self::nat_unix_native_dispatcher_utimes0,
      ("sun/nio/fs/UnixNativeDispatcher", "futimens0", "(IJJ)V") => Self::nat_unix_native_dispatcher_futimens0,
      ("sun/nio/fs/UnixNativeDispatcher", "openat0", "(JJII)I") => Self::nat_unix_native_dispatcher_openat0,
      ("sun/nio/fs/UnixNativeDispatcher", "unlinkat0", "(JJI)V") => Self::nat_unix_native_dispatcher_unlinkat0,
      ("sun/nio/fs/UnixNativeDispatcher", "renameat0", "(IJIJ)V") => Self::nat_unix_native_dispatcher_renameat0,
      // HotSpot: UnixNativeDispatcher.c — readlink0
      ("sun/nio/fs/UnixNativeDispatcher", "readlink0", "(J)[B") => Self::nat_unix_native_dispatcher_readlink0,
      (
        "jdk/internal/reflect/DirectMethodHandleAccessor$NativeAccessor",
        "invoke0",
        "(Ljava/lang/reflect/Method;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
      ) => Self::nat_direct_method_handle_accessor_native_accessor_invoke0,
      ("sun/nio/ch/FileKey", "initIDs", "()V") |
      // Linux FileDispatcherImpl.c init0: caches a fieldID + probes statx —
      // both irrelevant here (fields by name; no statx use).
      ("sun/nio/ch/FileDispatcherImpl", "init0", "()V") |
      // Linux LinuxNativeDispatcher.c init: caches UnixMountEntry fieldIDs.
      ("sun/nio/fs/LinuxNativeDispatcher", "init", "()V") |
      ("java/util/zip/Inflater", "initIDs", "()V") |
      ("java/util/zip/Deflater", "initIDs", "()V") => Self::nat_io_util_init_i_ds,
      ("sun/nio/ch/FileKey", "init", "(Ljava/io/FileDescriptor;)V") => Self::nat_file_key_init,
      // JDK 25+ libnio FileKey.c: static init(fd, long[2]) — RESTARTABLE fstat,
      // then SetLongArrayRegion(finfo, 0, 2, {st_dev, st_ino}); on failure
      // JNU_ThrowIOExceptionWithLastError(env, "fstat failed").
      ("sun/nio/ch/FileKey", "init", "(Ljava/io/FileDescriptor;[J)V") => Self::nat_file_key_init_2,
      ("sun/nio/ch/NativeThread", "init", "()V") => Self::nat_native_thread_init,
      // JDK 25+ libnio NativeThread.c supportPendingSignals0: platform
      // constant. The Linux libnio.so returns JNI_FALSE (verified by
      // disassembly of the JDK 25.0.2 linux-x64 build), so UnixDispatcher
      // signals blocked threads AFTER preClose0's dup2. Non-Linux Unix
      // (macOS) returns JNI_TRUE in the OpenJDK source's #if (not verified here).
      ("sun/nio/ch/NativeThread", "supportPendingSignals0", "()Z") => Self::nat_native_thread_support_pending_signals0,
      ("sun/nio/ch/NativeThread", "current0", "()J") => Self::nat_native_thread_current0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "read0", "(Ljava/io/FileDescriptor;JI)I") => Self::nat_unix_file_dispatcher_impl_read0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "pread0", "(Ljava/io/FileDescriptor;JIJ)I") => Self::nat_unix_file_dispatcher_impl_pread0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "readv0", "(Ljava/io/FileDescriptor;JI)J") => Self::nat_unix_file_dispatcher_impl_readv0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "write0", "(Ljava/io/FileDescriptor;JI)I") => Self::nat_unix_file_dispatcher_impl_write0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "pwrite0", "(Ljava/io/FileDescriptor;JIJ)I") => Self::nat_unix_file_dispatcher_impl_pwrite0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "writev0", "(Ljava/io/FileDescriptor;JI)J") => Self::nat_unix_file_dispatcher_impl_writev0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "seek0", "(Ljava/io/FileDescriptor;J)J") => Self::nat_unix_file_dispatcher_impl_seek0,
      // libnio UnixFileDispatcherImpl.c available0 (JDK 25+; FileInputStream /
      // FileChannel available()): FIONREAD for char devices, FIFOs and sockets,
      // otherwise (size - position) clamped to Integer.MAX_VALUE, with lseek
      // failures routed through handle() (EINTR → IOS_INTERRUPTED, else throw
      // IOException carrying the last error, as JNU_ThrowIOExceptionWithLastError).
      ("sun/nio/ch/UnixFileDispatcherImpl", "available0", "(Ljava/io/FileDescriptor;)I") => Self::nat_unix_file_dispatcher_impl_available0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "force0", "(Ljava/io/FileDescriptor;Z)I") |
      ("sun/nio/ch/FileDispatcherImpl", "force0", "(Ljava/io/FileDescriptor;Z)I") => Self::nat_unix_file_dispatcher_impl_force0,
      ("sun/nio/ch/FileDispatcherImpl", "transferTo0", "(Ljava/io/FileDescriptor;JJLjava/io/FileDescriptor;Z)J") => Self::nat_file_dispatcher_impl_transfer_to0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "truncate0", "(Ljava/io/FileDescriptor;J)I") => Self::nat_unix_file_dispatcher_impl_truncate0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "size0", "(Ljava/io/FileDescriptor;)J") => Self::nat_unix_file_dispatcher_impl_size0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "lock0", "(Ljava/io/FileDescriptor;ZJJZ)I") => Self::nat_unix_file_dispatcher_impl_lock0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "release0", "(Ljava/io/FileDescriptor;JJ)V") => Self::nat_unix_file_dispatcher_impl_release0,
      // 1:1 with java.base/unix/native/libnio/ch/UnixFileDispatcherImpl.c:251
      // `Java_sun_nio_ch_UnixFileDispatcherImpl_closeIntFD`. Inherited by the
      // leaf `FileDispatcherImpl` (macOS resolves the static-call site to the
      // leaf class), so we register both names.
      ("sun/nio/ch/UnixFileDispatcherImpl", "closeIntFD", "(I)V") |
      ("sun/nio/ch/FileDispatcherImpl", "closeIntFD", "(I)V") => Self::nat_unix_file_dispatcher_impl_close_int_fd,
      ("sun/nio/ch/UnixFileDispatcherImpl", "allocationGranularity0", "()J") => Self::nat_unix_file_dispatcher_impl_allocation_granularity0,
      ("sun/nio/ch/UnixFileDispatcherImpl", "setDirect0", "(Ljava/io/FileDescriptor;)I") => Self::nat_unix_file_dispatcher_impl_set_direct0,
      // HotSpot: java.base/macosx/native/libnio/ch/KQueue.c
      // Layout queries — return sizeof(struct kevent) and offsets of its
      // ident/filter/flags fields. Java code uses these to read kevents
      // out of a native buffer it allocates with Unsafe.allocateMemory.
      // On 64-bit macOS: kevent is { uintptr_t ident; int16_t filter;
      // uint16_t flags; uint32_t fflags; intptr_t data; void* udata; }
      // → sizeof = 32, ident@0, filter@8, flags@10.
      (
        "jdk/internal/reflect/DirectConstructorHandleAccessor$NativeAccessor",
        "newInstance0",
        "(Ljava/lang/reflect/Constructor;[Ljava/lang/Object;)Ljava/lang/Object;",
      ) => Self::nat_direct_constructor_handle_accessor_native_accessor_new_instance0,
      (
        "java/lang/Module",
        "defineModule0",
        "(Ljava/lang/Module;ZLjava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)V",
      ) => Self::nat_module_define_module0,
      ("java/lang/Double", "longBitsToDouble", "(J)D") => Self::nat_double_long_bits_to_double,
      ("java/lang/Module", "addReads0", "(Ljava/lang/Module;Ljava/lang/Module;)V") => Self::nat_module_add_reads0,
      ("java/lang/Module", "addExportsToAll0", "(Ljava/lang/Module;Ljava/lang/String;)V") => Self::nat_module_add_exports_to_all0,
      ("java/lang/Module", "addExportsToAllUnnamed0", "(Ljava/lang/Module;Ljava/lang/String;)V") => Self::nat_module_add_exports_to_all_unnamed0,
      (
        "java/lang/Module",
        "addExports0",
        "(Ljava/lang/Module;Ljava/lang/String;Ljava/lang/Module;)V",
      ) => Self::nat_module_add_exports0,
      ("java/io/FileOutputStream", "initIDs", "()V") => Self::nat_file_output_stream_init_i_ds,
      ("java/io/FileOutputStream", "open0", "(Ljava/lang/String;Z)V") => Self::nat_file_output_stream_open0,
      ("java/io/FileOutputStream", "writeBytes", "([BIIZ)V") => Self::nat_file_output_stream_write_bytes,
      // HotSpot: FileOutputStream.c Java_java_io_FileOutputStream_write — single byte.
      ("java/io/FileOutputStream", "write", "(IZ)V") => Self::nat_file_output_stream_write,
      // HotSpot: RandomAccessFile.c Java_java_io_RandomAccessFile_open0
      ("java/io/RandomAccessFile", "open0", "(Ljava/lang/String;I)V") => Self::nat_random_access_file_open0,
      ("java/io/RandomAccessFile", "initIDs", "()V") => Self::nat_random_access_file_init_i_ds,
      ("java/io/RandomAccessFile", "length0", "()J") => Self::nat_random_access_file_length0,
      ("java/io/RandomAccessFile", "setLength0", "(J)V") => Self::nat_random_access_file_set_length0,
      ("java/io/RandomAccessFile", "getFilePointer", "()J") => Self::nat_random_access_file_get_file_pointer,
      ("java/io/RandomAccessFile", "seek0", "(J)V") => Self::nat_random_access_file_seek0,
      ("java/io/RandomAccessFile", "writeBytes0", "([BII)V") => Self::nat_random_access_file_write_bytes0,
      ("java/io/RandomAccessFile", "readBytes0", "([BII)I") => Self::nat_random_access_file_read_bytes0,
      ("java/io/RandomAccessFile", "read0", "()I") => Self::nat_random_access_file_read0,
      ("java/io/RandomAccessFile", "write0", "(I)V") => Self::nat_random_access_file_write0,
      ("java/io/RandomAccessFile", "close0", "()V") => Self::nat_random_access_file_close0,
      ("java/net/Inet6AddressImpl", "getLocalHostName", "()Ljava/lang/String;") |
      ("java/net/Inet4AddressImpl", "getLocalHostName", "()Ljava/lang/String;") => Self::nat_inet6_address_impl_get_local_host_name,
      // DNS resolution. Both impls declare the same private native
      // lookupAllHostAddr(String host, int characteristics) -> InetAddress[].
      // 1:1 with Inet6AddressImpl.c: getaddrinfo(host) then build Inet4/Inet6
      // Address objects with hostName set; the family filter + ordering follow
      // the LookupPolicy characteristics bits (net_util.c). getaddrinfo is
      // cross-platform, so one impl serves both Inet4AddressImpl (IPv4-only
      // characteristics) and Inet6AddressImpl.
      ("java/net/Inet6AddressImpl", "lookupAllHostAddr", "(Ljava/lang/String;I)[Ljava/net/InetAddress;") |
      ("java/net/Inet4AddressImpl", "lookupAllHostAddr", "(Ljava/lang/String;I)[Ljava/net/InetAddress;") => Self::nat_inet6_address_impl_lookup_all_host_addr,
      // java.io.ObjectStreamClass: initNative just caches NoSuchMethodError in
      // HotSpot (we resolve by name, so it's a no-op). hasStaticInitializer(cl)
      // reports whether the class declares a <clinit> — used to decide whether
      // serialization must run the static initializer on the reconstituted class.
      ("java/io/ObjectStreamClass", "initNative", "()V") => Self::nat_object_stream_class_init_native,
      ("java/io/ObjectStreamClass", "hasStaticInitializer", "(Ljava/lang/Class;)Z") => Self::nat_object_stream_class_has_static_initializer,
      ("java/lang/reflect/Array", "newArray", "(Ljava/lang/Class;I)Ljava/lang/Object;") => Self::nat_array_new_array,
      ("java/lang/reflect/Array", "multiNewArray", "(Ljava/lang/Class;[I)Ljava/lang/Object;") => Self::nat_array_multi_new_array,
      ("java/lang/reflect/Array", "getLength", "(Ljava/lang/Object;)I") => Self::nat_array_get_length,
      ("java/lang/reflect/Array", "get", "(Ljava/lang/Object;I)Ljava/lang/Object;") => Self::nat_array_get,
      ("java/lang/reflect/Array", "getBoolean", "(Ljava/lang/Object;I)Z") => Self::nat_array_get_boolean,
      ("java/lang/reflect/Array", "getByte", "(Ljava/lang/Object;I)B") => Self::nat_array_get_byte,
      ("java/lang/reflect/Array", "getChar", "(Ljava/lang/Object;I)C") => Self::nat_array_get_char,
      ("java/lang/reflect/Array", "getShort", "(Ljava/lang/Object;I)S") => Self::nat_array_get_short,
      ("java/lang/reflect/Array", "getInt", "(Ljava/lang/Object;I)I") => Self::nat_array_get_int,
      ("java/lang/reflect/Array", "getLong", "(Ljava/lang/Object;I)J") => Self::nat_array_get_long,
      ("java/lang/reflect/Array", "getFloat", "(Ljava/lang/Object;I)F") => Self::nat_array_get_float,
      ("java/lang/reflect/Array", "getDouble", "(Ljava/lang/Object;I)D") => Self::nat_array_get_double,
      // java.lang.reflect.Array.set(Object array, int index, Object value):
      // unbox `value` to the array's element type with primitive widening
      // (HotSpot Reflection::array_set). Wrong type -> IllegalArgumentException;
      // out of range -> ArrayIndexOutOfBoundsException; null array -> IAE.
      ("java/lang/reflect/Array", "set", "(Ljava/lang/Object;ILjava/lang/Object;)V") => Self::nat_array_set,
      ("java/lang/reflect/Array", "setBoolean", "(Ljava/lang/Object;IZ)V")
      | ("java/lang/reflect/Array", "setByte", "(Ljava/lang/Object;IB)V")
      | ("java/lang/reflect/Array", "setChar", "(Ljava/lang/Object;IC)V")
      | ("java/lang/reflect/Array", "setShort", "(Ljava/lang/Object;IS)V")
      | ("java/lang/reflect/Array", "setInt", "(Ljava/lang/Object;II)V") => Self::nat_array_set_boolean,
      ("java/lang/reflect/Array", "setLong", "(Ljava/lang/Object;IJ)V") => Self::nat_array_set_long,
      ("java/lang/reflect/Array", "setFloat", "(Ljava/lang/Object;IF)V") => Self::nat_array_set_float,
      ("java/lang/reflect/Array", "setDouble", "(Ljava/lang/Object;ID)V") => Self::nat_array_set_double,
      ("java/lang/String", "intern", "()Ljava/lang/String;") => Self::nat_string_intern,
      ("java/util/zip/CRC32", "update", "(II)I") => Self::nat_crc32_update,
      ("java/util/zip/CRC32", "updateBytes0", "(I[BII)I") => Self::nat_crc32_update_bytes0,
      ("java/util/zip/CRC32", "updateByteBuffer0", "(IJII)I") => Self::nat_crc32_update_byte_buffer0,
      // jdk.internal.perf.Perf.createLong(name, variability, units, value) —
      // HotSpot hands back a DirectByteBuffer over an 8-byte slot in the perf
      // data memory. We have no perfdata region, so back each counter with its
      // own 8-byte native allocation seeded with the initial value. PerfCounter
      // reads/writes it via LongBuffer; nothing else depends on the layout.
      ("jdk/internal/perf/Perf", "createLong",
        "(Ljava/lang/String;IIJ)Ljava/nio/ByteBuffer;") => Self::nat_perf_create_long,
      // java.util.zip.Adler32 — adler-32 checksum (zlib adler32.c). The running
      // value packs two mod-65521 sums: low 16 bits = s1 (starts at 1), high 16
      // bits = s2 (starts at 0).
      ("java/util/zip/Adler32", "update", "(II)I") => Self::nat_adler32_update,
      ("java/util/zip/Adler32", "updateBytes", "(I[BII)I") => Self::nat_adler32_update_bytes,
      ("java/util/zip/Adler32", "updateByteBuffer", "(IJII)I") => Self::nat_adler32_update_byte_buffer,
      // ── java.util.zip.Deflater / Inflater (zlib via flate2) ──
      ("java/util/zip/Deflater", "init", "(IIZ)J") => Self::nat_deflater_init,
      ("java/util/zip/Inflater", "init", "(Z)J") => Self::nat_inflater_init,
      ("java/util/zip/Deflater", "deflateBytesBytes",
        "(J[BII[BIIII)J") => Self::nat_deflater_deflate_bytes_bytes,
      ("java/util/zip/Inflater", "inflateBytesBytes",
        "(J[BII[BII)J") => Self::nat_inflater_inflate_bytes_bytes,
      ("java/util/zip/Deflater", "getAdler", "(J)I") |
      ("java/util/zip/Inflater", "getAdler", "(J)I") => Self::nat_deflater_get_adler,
      ("java/util/zip/Deflater", "reset", "(J)V") |
      ("java/util/zip/Inflater", "reset", "(J)V") => Self::nat_deflater_reset,
      ("java/util/zip/Deflater", "end", "(J)V") |
      ("java/util/zip/Inflater", "end", "(J)V") => Self::nat_deflater_end,
      ("java/lang/StackStreamFactory", "checkStackWalkModes", "()Z") => Self::nat_stack_stream_factory_check_stack_walk_modes,
      ("java/lang/StackStreamFactory$AbstractStackWalker", "callStackWalk", _) => Self::nat_call_stack_walk,
      ("java/lang/StackStreamFactory$AbstractStackWalker", "fetchStackFrames", _) => Self::nat_fetch_stack_frames,
      ("java/lang/StackFrameInfo", "expandStackFrameInfo", "()V") => Self::nat_expand_stack_frame_info,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetIntAt
      ("jdk/internal/reflect/ConstantPool", "getIntAt0", "(Ljava/lang/Object;I)I") => Self::nat_constant_pool_get_int_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetDoubleAt
      ("jdk/internal/reflect/ConstantPool", "getDoubleAt0", "(Ljava/lang/Object;I)D") => Self::nat_constant_pool_get_double_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetFloatAt
      ("jdk/internal/reflect/ConstantPool", "getFloatAt0", "(Ljava/lang/Object;I)F") => Self::nat_constant_pool_get_float_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetLongAt
      ("jdk/internal/reflect/ConstantPool", "getLongAt0", "(Ljava/lang/Object;I)J") => Self::nat_constant_pool_get_long_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetStringAt
      ("jdk/internal/reflect/ConstantPool", "getStringAt0", "(Ljava/lang/Object;I)Ljava/lang/String;") => Self::nat_constant_pool_get_string_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetTagAt
      ("jdk/internal/reflect/ConstantPool", "getTagAt0", "(Ljava/lang/Object;I)B") => Self::nat_constant_pool_get_tag_at0,
      // HotSpot: jvm.cpp JVM_ConstantPoolGetSize
      ("jdk/internal/reflect/ConstantPool", "getSize0", "(Ljava/lang/Object;)I") => Self::nat_constant_pool_get_size0,
      ("jdk/internal/reflect/ConstantPool", "getUTF8At0", "(Ljava/lang/Object;I)Ljava/lang/String;") => Self::nat_constant_pool_get_utf8_at0,
      // Broad class-level dispatchers (must come after specific method patterns)
      ("java/lang/Class", _, _) => Self::lookup_java_lang_class(class_name, name, type_str),
      ("java/lang/ClassLoader", _, _) => Self::lookup_java_lang_classloader(class_name, name, type_str),
      ("java/lang/invoke/MethodHandleNatives", _, _) => Self::lookup_java_lang_invoke_methodhandlenatives(class_name, name, type_str),
      ("jdk/internal/misc/Unsafe", _, _) => Self::nat_unsafe,
      ("jdk/internal/reflect/Reflection", _, _) => Self::lookup_jdk_internal_reflect_reflection(class_name, name, type_str),
      ("jdk/net/LinuxSocketOptions", _, _) => Self::lookup_jdk_net_linux(class_name, name, type_str),
      ("jdk/net/MacOSXSocketOptions", _, _) => Self::lookup_jdk_net_macos(class_name, name, type_str),
      #[cfg(target_os = "linux")]
      ("sun/nio/ch/Net", _, _) => Self::lookup_sun_nio_ch_net(class_name, name, type_str),
      ("sun/nio/ch/SocketDispatcher", _, _) => Self::lookup_sun_nio_ch_socketdispatcher(class_name, name, type_str),
      ("sun/nio/ch/IOUtil", _, _) => Self::lookup_sun_nio_ch_ioutil(class_name, name, type_str),
      ("java/io/FileInputStream", _, _) => Self::lookup_java_io_fileinputstream(class_name, name, type_str),
      ("java/io/FileDescriptor", _, _) => Self::lookup_java_io_filedescriptor(class_name, name, type_str),
      ("java/lang/ref/Reference", _, _) => Self::lookup_java_lang_ref_reference(class_name, name, type_str),
      // libjava PhantomReference.c: refersTo0 -> JVM_PhantomReferenceRefersTo,
      // clear0 (JDK 25+) -> JVM_ReferenceClear — the same VM entries that
      // Reference's own natives use (the phantom-strength access only matters
      // to concurrent collectors' load barriers).
      ("java/lang/ref/PhantomReference", "refersTo0", "(Ljava/lang/Object;)Z")
      | ("java/lang/ref/PhantomReference", "clear0", "()V") => Self::lookup_java_lang_ref_reference(class_name, name, type_str),
      _ => Self::nat_any_3,
    }
  }

  /// `(_, "registerNatives", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_register_natives(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    warn!("TODO: {} {} {}", class_name, name, type_str);
    Ok(types::Slot::NONE)
  }

  /// `("sun/management/VMManagementImpl", "getVersion0", "()Ljava/lang/String;")`
  #[allow(unused_variables)]
  fn nat_vm_management_get_version0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "2.0")?;
    Ok(types::Slot::obj_ref(str))
  }

  /// `("sun/management/VMManagementImpl", "initOptionalSupportFields", "()V")`
  #[allow(unused_variables)]
  fn nat_vm_management_init_optional_support_fields(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::NONE)
  }

  /// `("sun/management/VMManagementImpl", "getStartupTime", "()J")`
  #[allow(unused_variables)]
  fn nat_vm_management_get_startup_time(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::long(
      std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64 - 1000
    ))
  }

  /// `("sun/management/VMManagementImpl", "getVmArguments0", "()[Ljava/lang/String;")`
  #[allow(unused_variables)]
  fn nat_vm_management_get_vm_arguments0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let arr = vm!(self, heap).alloc_array("java/lang/String", vec![], 0)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("sun/management/VMManagementImpl", "getTotalClassCount", "()J") | ("sun/management/VMManagementImpl", "getUnloadedClassCount", "()J") | ("sun/management/VMManagementImpl", "getTotalThreadCount", "()J") | ("sun/management/VMManagementImpl", "getUptime0", "()J") | ("sun/management/VMManagementImpl", "getTotalCompileTime", "()J")`
  #[allow(unused_variables)]
  fn nat_vm_management_long_zero(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::long(0))
  }

  /// `("sun/management/VMManagementImpl", "getLiveThreadCount", "()I") | ("sun/management/VMManagementImpl", "getPeakThreadCount", "()I") | ("sun/management/VMManagementImpl", "getDaemonThreadCount", "()I") | ("sun/management/VMManagementImpl", "getAvailableProcessors", "()I")`
  #[allow(unused_variables)]
  fn nat_vm_management_int_one(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(1))
  }

  /// jmm_GetBoolAttribute (management.cpp): ThreadService defaults are
  /// cpu_time=true (os::is_thread_cpu_time_supported), allocated_memory=true,
  /// monitoring_contention=false (threadService.cpp init).
  /// `("sun/management/VMManagementImpl", "isThreadCpuTimeEnabled", "()Z") | ("sun/management/VMManagementImpl", "isThreadAllocatedMemoryEnabled", "()Z")`
  #[allow(unused_variables)]
  fn nat_vm_management_thread_attr_enabled(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(1))
  }

  /// `("sun/management/VMManagementImpl", "isThreadContentionMonitoringEnabled", "()Z")`
  #[allow(unused_variables)]
  fn nat_vm_management_is_thread_contention_monitoring_enabled(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(0))
  }

  /// `("sun/management/VMManagementImpl", _, _)`
  #[allow(unused_variables)]
  fn nat_vm_management_impl(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(Self::native_miss(class_name, name, type_str))
  }

  /// `(_, "platformProperties", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_platform_properties(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_platform_properties()
  }

  /// `("jdk/internal/util/SystemProps$Raw", "vmProperties", "()[Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_props_raw_vm_properties(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_vm_properties()
  }

  /// `("java/lang/Object", "hashCode", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_hash_code(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_hash_code(args)
  }

  /// `(_, "getClass", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_get_class(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_class(args)
  }

  /// `("java/lang/System", "arraycopy", "(Ljava/lang/Object;ILjava/lang/Object;II)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_arraycopy(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_arraycopy(args)
  }

  /// `(_, "floatToRawIntBits", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_float_to_raw_int_bits(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_float_to_raw_int_bits(args)
  }

  /// `("java/lang/Float", "intBitsToFloat", "(I)F")`
  fn nat_float_int_bits_to_float(&mut self, args: &crate::native::native_args::NativeArgs, _: &str, _: &str, _: &str) -> Result<types::Slot> {
    Ok(types::Slot::float(f32::from_bits(args.params[0].as_int() as u32)))
  }

  /// `(_, "floatToIntBits", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_float_to_int_bits(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_float_to_int_bits(args)
  }

  /// `(_, "doubleToRawLongBits", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_double_to_raw_long_bits(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_double_to_raw_long_bits(args)
  }

  /// `(_, "doubleToLongBits", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_double_to_long_bits(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_double_to_long_bits(args)
  }

  /// `(_, "fillInStackTrace", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_fill_in_stack_trace(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_fill_in_stack_trace(args)
  }

  /// `("java/lang/StackTraceElement", "initStackTraceElements", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_stack_trace_element_init_stack_trace_elements(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // initStackTraceElements(StackTraceElement[] elements, Object backtrace, int depth)
    self.get_stack_trace_elements(args.params[0].as_ref(), args.params[1].as_ref(), args.params[2].as_int())?;
    Ok(types::Slot::NONE)
  }

  /// `(_, "initialize", _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_initialize(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_initialize()
  }

  /// `("java/lang/Runtime", "gc", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_runtime_gc(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _recv = args.recv().as_ref();
    {
      let jvm_ptr = self as *mut Self;
      unsafe { (*jvm_ptr).do_gc_stw(crate::runtime::gc::Collection::Full); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("jdk/internal/misc/ScopedMemoryAccess", "closeScope0", "(Ljdk/internal/foreign/MemorySessionImpl;Ljdk/internal/misc/ScopedMemoryAccess$ScopedAccessError;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_scoped_memory_access_close_scope0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let error = args.params[1].as_ref();
    let session = args.params[0].as_ref();
    let _recv = args.recv().as_ref();
    self.close_scope_handshake(session, error);
    Ok(types::Slot::NONE)
  }

  /// `("jdk/internal/misc/CDS", "getCDSConfigStatus", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_cds_get_cds_config_status(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_cds_config_status()
  }

  /// `("jdk/internal/misc/CDS", "initializeFromArchive", "(Ljava/lang/Class;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_cds_initialize_from_archive(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_initialize_from_archive()
  }

  /// `("jdk/internal/misc/CDS", "getRandomSeedForDumping", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_cds_get_random_seed_for_dumping(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_random_seed_for_dumping()
  }

  /// `("java/lang/Thread", "getNextThreadIdOffset", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_get_next_thread_id_offset(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_next_thread_id_offset()
  }

  /// `("java/lang/System", "setIn0", "(Ljava/io/InputStream;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_set_in0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_set_in0(args)
  }

  /// `("java/lang/System", "setOut0", "(Ljava/io/PrintStream;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_set_out0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_set_out0(args)
  }

  /// `("java/lang/System", "setErr0", "(Ljava/io/PrintStream;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_set_err0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_set_err0(args)
  }

  /// `("java/lang/Object", "clone", "()Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_clone(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_clone(args)
  }

  /// `("jdk/internal/misc/Signal", "findSignal0", "(Ljava/lang/String;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_signal_find_signal0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_find_signal0(args)
  }

  /// `("jdk/internal/misc/Signal", "handle0", "(IJ)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_signal_handle0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_handle0(args)
  }

  /// `("java/util/TimeZone", "getSystemTimeZoneID", "(Ljava/lang/String;)Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_time_zone_get_system_time_zone_id(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _java_home = args.params[0];
    let tz_id = std::env::var("TZ").unwrap_or_else(|_| {
      // Read from /etc/localtime symlink on macOS/Linux
      std::fs::read_link("/etc/localtime").ok()
        .and_then(|p| p.to_str().map(|s| s.rsplit("/zoneinfo/").next().unwrap_or("UTC").to_string()))
        .unwrap_or_else(|| "UTC".to_string())
    });
    let tz_str = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &tz_id)?;
    Ok(types::Slot::obj_ref(tz_str))
  }

  /// `("java/util/TimeZone", "getSystemGMTOffsetID", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_time_zone_get_system_gmt_offset_id(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    use std::time::{SystemTime, UNIX_EPOCH};
    // Get local UTC offset using libc
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm); }
    let offset_secs = tm.tm_gmtoff as i32;
    let hours = offset_secs / 3600;
    let minutes = (offset_secs.abs() % 3600) / 60;
    let id = format!("GMT{:+03}:{:02}", hours, minutes);
    let s = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &id)?;
    Ok(types::Slot::obj_ref(s))
  }

  /// `("jdk/internal/misc/PreviewFeatures", "isPreviewEnabled", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_preview_features_is_preview_enabled(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(false as i32))
  }

  /// `("jdk/internal/misc/VM", "latestUserDefinedLoader0", "()Ljava/lang/ClassLoader;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_vm_latest_user_defined_loader0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // 1:1 HotSpot JVM_LatestUserDefinedLoader (jvm.cpp): walk the Java stack
    // top-down; for each frame's holder class take its defining class_loader
    // and return the FIRST that is (a) non-null and (b) NOT a subclass of
    // jdk/internal/reflect/SerializationConstructorAccessorImpl (the reflection
    // frame HotSpot skips). Used by ObjectInputStream.resolveClass so
    // deserialization resolves classes through the caller's loader (e.g. a
    // custom ClassLoader that defined the serialized class) rather than boot —
    // otherwise the deserialized object's Class differs from the original.
    //
    // Note on the platform-loader clause: HotSpot also skips the platform
    // loader, but our class mirrors carry classLoader=null for all boot/JDK
    // classes (see Heap::alloc_class_obj — only user-module classes get the
    // app loader), so those frames are already skipped by the non-null test;
    // we don't model a distinct platform loader oop.
    let mut loader = types::Slot::NULL;
    // Snapshot frame holder names first (immutable borrow) before resolving.
    let frame_classes: Vec<String> = self.java_vframes()
      .map(|f| f.class_name().to_string())
      .collect();
    for cn in frame_classes {
      let mirror = match vm!(self, heap).get_class_ref(&cn) { Some(r) => r, None => continue };
      let cl = vm!(self, heap).get_obj_view(mirror).ok()
        .and_then(|v| v.get_field("classLoader").ok())
        .map(|s| s.as_ref())
        .unwrap_or(0);
      if cl == 0 { continue; }
      // Skip the reflection SerializationConstructorAccessorImpl frame (exact
      // is_subclass_of check, matching HotSpot — not a name-substring heuristic).
      let is_ser_ctor = crate::runtime::types::check_type(
        vm_mut!(self, class_loader),
        "jdk/internal/reflect/SerializationConstructorAccessorImpl",
        &cn,
      ).unwrap_or(false);
      if is_ser_ctor { continue; }
      loader = types::Slot::obj_ref(cl);
      break;
    }
    Ok(loader)
  }

  /// `("jdk/internal/misc/VM", "getNanoTimeAdjustment", "(J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_vm_get_nano_time_adjustment(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset_secs = args.params[0].as_long();
    use std::time::{SystemTime, UNIX_EPOCH};
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    let nanos = now.as_nanos() as i64 - (offset_secs * 1_000_000_000);
    Ok(types::Slot::long(nanos))
  }

  /// `("jdk/internal/vm/ForeignLinkerSupport", "isSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_foreign_linker_support_is_supported0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(cfg!(all(target_os = "linux", target_arch = "x86_64")) as i32))
  }

  /// `("jdk/internal/foreign/abi/NativeEntryPoint", "makeDowncallStub", "(Ljava/lang/invoke/MethodType;Ljdk/internal/foreign/abi/ABIDescriptor;[Ljdk/internal/foreign/abi/VMStorage;[Ljdk/internal/foreign/abi/VMStorage;ZIZ)J")`
  #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_entry_point_make_downcall_stub(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _needs_transition = args.params[6].as_int();
    let captured_state_mask = args.params[5].as_int();
    let needs_return_buffer = args.params[4].as_int();
    let _return_moves = args.params[3];
    let _argument_moves = args.params[2];
    let _abi = args.params[1];
    let _method_type = args.params[0];
    if needs_return_buffer != 0 || captured_state_mask & !4 != 0 {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/UnsupportedOperationException",
        "foreign return buffers or requested captured state are not implemented",
      ).0);
      return Ok(types::Slot::NONE);
    }
    let stub = crate::native::foreign::make_stub(captured_state_mask as u32)?;
    Ok(types::Slot::long(stub))
  }

  /// `("jdk/internal/foreign/abi/NativeEntryPoint", "freeDowncallStub0", "(J)Z")`
  #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_entry_point_free_downcall_stub0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let stub = args.params[0].as_long();
    Ok(types::Slot::int(crate::native::foreign::free_stub(stub) as i32))
  }

  /// `("jdk/internal/loader/RawNativeLibraries", "load0", "(Ljdk/internal/loader/RawNativeLibraries$RawNativeLibraryImpl;Ljava/lang/String;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_raw_native_libraries_load0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_ref = args.params[1].as_ref();
    let library_ref = args.params[0].as_ref();
    let path = vm!(self, heap).get_string(path_ref)?;
    let path = std::ffi::CString::new(path)?;
    let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
    if !handle.is_null() {
      vm!(self, heap).get_obj_view(library_ref)?
        .put_field("handle", types::Slot::long(handle as i64))?;
    }
    Ok(types::Slot::int((!handle.is_null()) as i32))
  }

  /// `("jdk/internal/loader/RawNativeLibraries", "unload0", "(Ljava/lang/String;J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_raw_native_libraries_unload0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let handle = args.params[1].as_long();
    let _path = args.params[0];
    if handle != 0 {
      unsafe { libc::dlclose(handle as *mut libc::c_void); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("jdk/internal/loader/NativeLibrary", "findEntry0", "(JLjava/lang/String;)J") | ("jdk/internal/loader/RawNativeLibraries$RawNativeLibraryImpl", "findEntry0", "(JLjava/lang/String;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_library_find_entry0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let name_ref = args.params[1].as_ref();
    let handle = args.params[0].as_long();
    let address = if handle == 0 {
      0
    } else {
      let name = vm!(self, heap).get_string(name_ref)?;
      let name = std::ffi::CString::new(name)?;
      unsafe { libc::dlsym(handle as *mut libc::c_void, name.as_ptr()) as i64 }
    };
    Ok(types::Slot::long(address))
  }

  /// `("sun/management/MemoryImpl", "getMemoryUsage0", "(Z)Ljava/lang/management/MemoryUsage;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_memory_impl_get_memory_usage0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let is_heap = args.params[0].as_int() != 0;
    let _receiver = args.recv();
    let (used, committed, max) = if is_heap {
      let (used, committed) = vm!(self, heap).memory_usage();
      let committed = committed.max(used);
      let max = crate::runtime::gc::gc_threshold().max(committed) as i64;
      (used as i64, committed as i64, max)
    } else {
      // The VM does not account for non-heap pools.
      (0, 0, -1)
    };
    let usage_ref = self.new_instance("java/lang/management/MemoryUsage")?;
    let usage = vm!(self, heap).get_obj_view(usage_ref)?;
    usage.put_field("init", types::Slot::long(-1))?;
    usage.put_field("used", types::Slot::long(used))?;
    usage.put_field("committed", types::Slot::long(committed))?;
    usage.put_field("max", types::Slot::long(max))?;
    Ok(types::Slot::obj_ref(usage_ref))
  }

  /// `("java/lang/Thread", "currentThread", "()Ljava/lang/Thread;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_current_thread(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_current_thread()
  }

  /// `("java/security/AccessController", "isPrivileged", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_access_controller_is_privileged(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(true as i32))
  }

  /// `( "java/security/AccessController", "getStackAccessControlContext", "()Ljava/security/AccessControlContext;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_access_controller_get_stack_access_control_context(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_stack_access_control_context()
  }

  /// `("java/lang/Thread", "currentCarrierThread", "()Ljava/lang/Thread;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_current_carrier_thread(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_current_carrier_thread()
  }

  /// `("java/lang/Thread", "scopedValueCache", "()[Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_scoped_value_cache(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(self.scoped_value_cache)
  }

  /// `("java/lang/Thread", "setScopedValueCache", "([Ljava/lang/Object;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_set_scoped_value_cache(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.scoped_value_cache = args.params[0];
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "findScopedValueBindings", "()Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_find_scoped_value_bindings(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // Interpreted scopes keep their binding snapshot in Thread.scopedValueBindings.
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "ensureMaterializedForStackWalk", "(Ljava/lang/Object;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_ensure_materialized_for_stack_walk(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // Interpreter objects are already materialized on the heap.
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "setPriority0", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_set_priority0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_set_priority0(args)
  }

  /// `("java/lang/Thread", "setNativeName", "(Ljava/lang/String;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_set_native_name(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _name_ref = args.params[0];
    let _this = args.recv();
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "start0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_start0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_start0(args)
  }

  /// `("java/lang/Thread", "holdsLock", "(Ljava/lang/Object;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_holds_lock(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // JVM_HoldsLock: NPE on null, else ObjectSynchronizer::current_thread_holds_lock.
    let obj_ref = args.params[0].as_ref();
    if obj_ref == 0 {
      self.pending_exception = Some(self.alloc_exception("java/lang/NullPointerException").0);
      return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::int(self.holds_lock(obj_ref) as i32))
  }

  fn nat_thread_dump_threads(&mut self, args: &crate::native::native_args::NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<types::Slot> {
    self.dump_threads(args.params[0].as_ref())
  }

  fn nat_thread_get_stack_trace0(&mut self, args: &crate::native::native_args::NativeArgs, _class: &str, _name: &str, _descriptor: &str) -> Result<types::Slot> {
    self.async_get_stack_trace(args.recv().as_ref())
  }

  /// `("java/lang/Thread", "getThreads", "()[Ljava/lang/Thread;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_get_threads(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // JVM_GetAllThreads. Allocation doesn't collect, so the objects stay where they are.
    let elems: Vec<_> = vm_direct!(self, thread_registry).thread_objects().into_iter().map(types::Slot::obj_ref).collect();
    let len = elems.len();
    let arr = vm!(self, heap).alloc_array("java/lang/Thread", elems, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("java/lang/NullPointerException", "getExtendedNPEMessage", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_null_pointer_exception_get_extended_npe_message(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    Ok(types::Slot::NULL)
  }

  /// `("java/lang/Thread", "clearInterruptEvent", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_clear_interrupt_event(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "interrupt0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_interrupt0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // HotSpot JavaThread::interrupt(): the Java-level `interrupted` field is
    // already set by Thread.interrupt() bytecode BEFORE interrupt0 is called;
    // this native is the VM wakeup hook. 1:1 with javaThread.cpp:
    //   _SleepEvent->unpark();   — wake a Thread.sleep
    //   parker()->unpark();      — wake a LockSupport.park
    //   (ObjectMonitor wakeup)   — wake an Object.wait
    // Without this, an idle ThreadPoolExecutor worker blocked in
    // getTask() -> LockSupport.park / awaitNanos NEVER sees shutdown()'s
    // interrupt — shutdown/awaitTermination hangs (JUC ShutdownProbe,
    // ScheduledTickleService, ModifyCorePoolSize, DecorateTask, ToArray).
    let this_ref = args.recv().as_ref();
    if this_ref != 0 {
      vm_direct!(self, thread_registry).interrupt_by_ref(this_ref);
      // ObjectMonitor wakeup: if the target is waiting in Object.wait on some
      // monitor, notify_all its wait set so it re-checks its interrupt flag.
      // HotSpot pings the specific ObjectMonitor the thread waits on; we
      // don't track the current-wait monitor per thread, so wake ALL waiters
      // of every monitor (spurious wakeups are permitted by the JLS — each
      // waiter re-checks its condition/interrupt and re-parks if not for it).
      vm_direct!(self, monitor_table).notify_all_monitors();
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "yield0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_yield0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // Static method: no `this` to pop
    std::thread::yield_now();
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Thread", "sleepNanos0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_thread_sleep_nanos0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let nanos = args.params[0].as_long();
    // JVM_SleepNanos: if the interrupt flag is set, clear it and throw
    // InterruptedException immediately (before sleeping).
    if self.check_and_clear_interrupt() {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/InterruptedException", "sleep interrupted").0);
      return Ok(types::Slot::NONE);
    }
    if nanos > 0 {
      // HotSpot JavaThread::sleep_nanos: reset the _SleepEvent before
      // parking — a stale unpark from a PREVIOUS interrupt (whose permit was
      // never consumed because that sleep threw at entry) must not wake this
      // sleep instantly.
      self.sync.sleep_event.reset();
      // Publish SLEEPING (HotSpot JavaThreadSleepState) for getState().
      self.set_thread_status(java_thread_status::SLEEPING);
      // Safepoint-safe region: a sleeping thread's frames are stable, so a
      // GC coordinator can scan them via jt_ptr without waiting on us.
      self.transition_to_native(true);
      // Interruptible sleep on the per-thread _SleepEvent (HotSpot
      // JavaThread::sleep_nanos): park with timeout in a loop; interruption
      // has precedence over timing out, and a spurious/stale wakeup re-parks
      // for the REMAINING time. A plain std::thread::sleep is NOT
      // interruptible (breaks ThreadPoolExecutor shutdown paths).
      let mut prev = std::time::Instant::now();
      let mut nanos_remaining = nanos;
      let interrupted = loop {
        if self.peek_interrupt() { break true; }
        if nanos_remaining <= 0 { break false; }
        self.sync.sleep_event.park(false, nanos_remaining);
        let now = std::time::Instant::now();
        nanos_remaining -= now.duration_since(prev).as_nanos() as i64;
        prev = now;
      };
      self.transition_from_native();
      self.unwind_if_shut_down();
      self.set_thread_status(java_thread_status::RUNNABLE);
      // Woke via interrupt? Clear the flag and throw (JVM_SleepNanos).
      if interrupted && self.check_and_clear_interrupt() {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/InterruptedException", "sleep interrupted").0);
        return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/ref/Finalizer", "isFinalizationEnabled", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_finalizer_is_finalization_enabled(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_is_finalization_enabled()
  }

  /// JVM_ReportFinalizationComplete. It counts for the FinalizerStatistics event of JFR, which
  /// this VM doesn't have.
  fn nat_finalizer_report_complete(&mut self, _args: &crate::native::native_args::NativeArgs, _class_name: &str, _name: &str, _type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Object", "notifyAll", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_notify_all(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let obj_ref = args.recv().as_ref();
    if obj_ref != 0 {
      // HotSpot ObjectSynchronizer::notifyall CHECK_OWNER (JLS §17.2.4).
      if !self.monitor_notify(obj_ref, true) {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/IllegalMonitorStateException",
          "current thread is not owner").0);
        return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Object", "notify", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_notify(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let obj_ref = args.recv().as_ref();
    if obj_ref != 0 {
      // HotSpot ObjectSynchronizer::notify CHECK_OWNER (JLS §17.2.4).
      if !self.monitor_notify(obj_ref, false) {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/IllegalMonitorStateException",
          "current thread is not owner").0);
        return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Object", "wait0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_wait0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let timeout_ms = args.params[0].as_long();
    let obj_ref = args.recv().as_ref();
    // HotSpot ObjectMonitor::wait CHECK_OWNER — must throw BEFORE the
    // interrupt check per ObjectSynchronizer::wait's order (JLS §17.2.4).
    if obj_ref != 0
      && !self.holds_lock(obj_ref)
    {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/IllegalMonitorStateException",
        "current thread is not owner").0);
      return Ok(types::Slot::NONE);
    }
    // ObjectMonitor::wait: if already interrupted, clear the flag and throw
    // InterruptedException before parking. (join() uses wait() internally,
    // so this also gives join its interrupt behavior.)
    if self.check_and_clear_interrupt() {
      self.pending_exception = Some(self.alloc_exception_msg(
        "java/lang/InterruptedException", "").0);
      return Ok(types::Slot::NONE);
    }
    if obj_ref != 0 {
      // ObjectSynchronizer::wait inflates: a fast lock held by this thread
      // becomes an owned ObjectMonitor with the same hold count.
      let monitor = self.inflate(obj_ref);
      // Publish IN_OBJECT_WAIT[_TIMED] (HotSpot ObjectMonitor::wait sets it
      // via JavaThreadInObjectWaitState) so Thread.getState() reports
      // WAITING/TIMED_WAITING while blocked in wait().
      let status = if timeout_ms == 0 { java_thread_status::IN_OBJECT_WAIT }
                   else { java_thread_status::IN_OBJECT_WAIT_TIMED };
      self.set_thread_status(status);
      self.transition_to_native(true);
      monitor.wait(timeout_ms);
      self.transition_from_native();
      self.unwind_if_shut_down();
      self.set_thread_status(java_thread_status::RUNNABLE);
      // Woken by interrupt? Clear the flag and throw (ObjectMonitor::wait
      // does is_interrupted(true) after re-acquiring the monitor).
      if self.check_and_clear_interrupt() {
        self.pending_exception = Some(self.alloc_exception_msg(
          "java/lang/InterruptedException", "").0);
        return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `( "jdk/internal/loader/BootLoader", "setBootLoaderUnnamedModule0", "(Ljava/lang/Module;)V", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_boot_loader_set_boot_loader_unnamed_module0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_set_boot_loader_unnamed_module0(args)
  }

  /// `( "jdk/internal/loader/BootLoader", "getSystemPackageLocation", "(Ljava/lang/String;)Ljava/lang/String;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_boot_loader_get_system_package_location(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let name_ref = args.params[0].as_ref();
    let pkg_name = vm!(self, heap).get_string(name_ref)?;
    // HotSpot ClassLoader::get_system_package: consult the BOOT loader's
    // package table only. A boot-layer (jimage) package → its module
    // location "jrt:/<module>"; an app-classpath package (unnamed module /
    // user classpath) → null. Returning "jrt:/unnamed" for the latter makes
    // BootLoader$PackageHelper.findModule throw "unnamed not loaded" (the
    // netty NetUtil.<clinit> → log4j getPackage crash during server bind).
    match vm!(self, class_loader).modulemanager.boot_package_location(&pkg_name) {
      Some(loc) => {
        let loc_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &loc)?;
        Ok(types::Slot::obj_ref(loc_ref))
      }
      None => Ok(types::Slot::NULL),
    }
  }

  /// `("java/lang/System", "mapLibraryName", "(Ljava/lang/String;)Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_map_library_name(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_map_library_name(args)
  }

  /// `("java/lang/System", "nanoTime", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_nano_time(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::long(crate::runtime::time::nano_time()))
  }

  /// `( "jdk/internal/loader/NativeLibraries", "findBuiltinLib", "(Ljava/lang/String;)Ljava/lang/String;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_libraries_find_builtin_lib(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_find_builtin_lib(args)
  }

  /// `("java/lang/SecurityManager", "getClassContext", "()[Ljava/lang/Class;") | ("org/apache/logging/log4j/util/PrivateSecurityManagerStackTraceUtil$PrivateSecurityManager", "getClassContext", "()[Ljava/lang/Class;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_security_manager_get_class_context(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    let mut classes: Vec<types::Slot> = vec![];
    let frame_classes: Vec<String> = self.java_vframes().skip(1).take(10)
      .map(|f| f.class_name().to_string())
      .collect();
    for cn in frame_classes {
      if let Ok(cls) = vm!(self, heap).alloc_class_obj(vm_mut!(self, class_loader), &cn) {
        classes.push(types::Slot::obj_ref(cls));
      }
    }
    let len = classes.len();
    let arr = vm!(self, heap).alloc_array("java/lang/Class", classes, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("com/sun/jna/Native", "getNativeVersion", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_native_version(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let s = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "7.0.2")?;
    Ok(types::Slot::obj_ref(s))
  }

  /// `("com/sun/jna/Native", "getAPIChecksum", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_api_checksum(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let s = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "")?;
    Ok(types::Slot::obj_ref(s))
  }

  /// `("com/sun/jna/Native", "sizeof", "(I)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_sizeof(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let type_id = args.params[0].as_int();
    // JNA type codes: 0=pointer, 1=long, 2=wchar_t, 3=size_t, 4=bool
    let size = match type_id {
      0 | 1 | 3 => 8, // pointer, long, size_t on 64-bit
      2 => 4,          // wchar_t on macOS
      4 => 1,          // bool
      _ => 8,
    };
    Ok(types::Slot::int(size))
  }

  /// `("com/sun/jna/Native", "initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // no-op without native library
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "getLastError", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_last_error(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let errno = crate::utils::errno();
    Ok(types::Slot::int(errno))
  }

  /// `("com/sun/jna/Native", "setLastError", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_last_error(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let val = args.params[0].as_int();
    crate::utils::set_errno(val);
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "open", "(Ljava/lang/String;I)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_open(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _flags = args.params[1].as_int();
    let path_ref = args.params[0].as_ref();
    let path = vm!(self, heap).get_string(path_ref)?;
    // Try exact path first, then common framework/library paths
    let base_name = path.strip_prefix("lib").unwrap_or(&path);
    let base_name = base_name.strip_suffix(".dylib").unwrap_or(base_name);
    let paths_to_try = vec![
      path.clone(),
      format!("/System/Library/Frameworks/{}.framework/{}", base_name, base_name),
      format!("/usr/lib/{}", path),
      format!("/usr/lib/lib{}.dylib", base_name),
    ];
    let mut handle = std::ptr::null_mut();
    for p in &paths_to_try {
      let cstr = std::ffi::CString::new(p.as_str())?;
      handle = unsafe { libc::dlopen(cstr.as_ptr(), libc::RTLD_LAZY) };
      if !handle.is_null() { break; }
    }
    Ok(types::Slot::long(handle as i64))
  }

  /// `("com/sun/jna/Native", "close", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_close(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let handle = args.params[0].as_long();
    if handle != 0 { unsafe { libc::dlclose(handle as *mut libc::c_void); } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "findSymbol", "(JLjava/lang/String;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_find_symbol(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let name_ref = args.params[1].as_ref();
    let handle = args.params[0].as_long();
    let name = vm!(self, heap).get_string(name_ref)?;
    let cname = std::ffi::CString::new(name)?;
    let sym = unsafe { libc::dlsym(handle as *mut libc::c_void, cname.as_ptr()) };
    Ok(types::Slot::long(sym as i64))
  }

  /// `("com/sun/jna/Native", "invokeInt", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)I") | ("com/sun/jna/Native", "invokeLong", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J") | ("com/sun/jna/Native", "invokeVoid", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)V") | ("com/sun/jna/Native", "invokePointer", "(Lcom/sun/jna/Function;JI[Ljava/lang/Object;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_invoke_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let args_ref = args.params[3]; // Object[]
    let _call_flags = args.params[2].as_int();
    let fn_ptr = args.params[1].as_long() as usize;
    let _function_obj = args.params[0]; // Function
    // Read args from Object[] — each element is a boxed native value (Integer/Long/Pointer)
    let mut maybe_args: Vec<Option<u64>> = Vec::new();
    if !args_ref.is_null() {
      let arr_ref = args_ref.as_ref();
      if let Ok(arr) = vm!(self, heap).get_array_view(arr_ref) {
        for i in 0..arr.len() {
          if let Ok(elem) = arr.get(i) {
            let r = elem.as_ref();
            let val: Option<u64> = if r == 0 {
              Some(0) // NULL is valid for nullable args (e.g. allocator)
            } else if vm!(self, heap).get_array_view(r).is_ok() {
              self.jna_array_to_native_ptr(r)
            } else if vm!(self, heap).get_obj_view(r).is_ok() {
              self.jna_extract_native_arg(r)
            } else {
              Some(elem.0) // raw int/long value
            };
            maybe_args.push(val);
          }
        }
      }
    }
    let all_resolved: Option<Vec<u64>> = maybe_args.into_iter().collect();
    if fn_ptr != 0 {
      if let Some(native_args) = all_resolved {
        log::debug!("[JNA_FFI] fn_ptr={:#x} args={:?} type={}", fn_ptr, native_args, type_str);
        crate::utils::set_errno(0);
        let result = unsafe {
          crate::runtime::nativelibs::NativeLibManager::call_native(
            fn_ptr as *const std::ffi::c_void,
            &native_args,
          )
        };
        if type_str.ends_with(")I") {
          return Ok(types::Slot::int(result as i32));
        } else if type_str.ends_with(")J") {
          return Ok(types::Slot::long(result));
        }
      } else {
        return Err(eyre!(errors::InternalError::General(
          format!("JNA FFI call refused: unresolved arg. fn={:#x}", fn_ptr)
        )));
      }
    } else {
      return Err(eyre!(errors::InternalError::General(
        "JNA FFI call with null function pointer".to_string()
      )));
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "ffi_prep_cif", "(IIJJ)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_ffi_prep_cif(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // ffi_prep_cif(abi, nargs, rtype_ptr, atypes_ptr) -> cif_handle
    let _atypes = args.params[3].as_long();
    let _rtype = args.params[2].as_long();
    let nargs = args.params[1].as_int();
    let _abi = args.params[0].as_int();
    // Store nargs in native memory so ffi_call can use it
    let cif_ptr = unsafe { libc::malloc(16) as *mut i64 };
    unsafe {
      *cif_ptr = nargs as i64; // store nargs
      *cif_ptr.add(1) = 0;     // reserved
    }
    Ok(types::Slot::long(cif_ptr as i64))
  }

  /// `("com/sun/jna/Native", "ffi_call", "(JJJJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_ffi_call(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // ffi_call(cif, fn_ptr, rvalue_ptr, avalue_ptrs)
    let avalues_ptr = args.params[3].as_long() as usize;
    let rvalue_ptr = args.params[2].as_long() as usize;
    let fn_ptr = args.params[1].as_long() as usize;
    let cif_ptr = args.params[0].as_long() as *const i64;

    if fn_ptr == 0 {
      if rvalue_ptr != 0 { unsafe { *(rvalue_ptr as *mut i64) = 0; } }
    } else if avalues_ptr == 0 {
      // No args — call with empty args
      crate::utils::set_errno(0);
      let result = unsafe {
        crate::runtime::nativelibs::NativeLibManager::call_native(
          fn_ptr as *const std::ffi::c_void, &[],
        )
      };
      if rvalue_ptr != 0 { unsafe { *(rvalue_ptr as *mut i64) = result; } }
    } else {
      let nargs: usize = if !cif_ptr.is_null() { unsafe { (*cif_ptr) as usize }.min(8) } else { 0 };

      // Read arg pointers and validate them
      let ptrs = avalues_ptr as *const *const u64;
      let mut args = Vec::with_capacity(nargs);
      let mut valid = true;
      for i in 0..nargs {
        let arg_ptr = unsafe { *ptrs.add(i) };
        if arg_ptr.is_null() || (arg_ptr as usize) < 0x1000 {
          valid = false;
          break;
        }
        args.push(unsafe { *arg_ptr });
      }

      if valid {
        crate::utils::set_errno(0);
        let result = unsafe {
          crate::runtime::nativelibs::NativeLibManager::call_native(
            fn_ptr as *const std::ffi::c_void, &args,
          )
        };
        if rvalue_ptr != 0 { unsafe { *(rvalue_ptr as *mut i64) = result; } }
      } else {
        return Err(eyre!(errors::InternalError::General(
          format!("ffi_call: invalid arg pointer at fn={:#x} nargs={}", fn_ptr, nargs)
        )));
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "malloc", "(J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_malloc(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let size = args.params[0].as_long();
    let ptr = unsafe { libc::malloc(size as usize) };
    Ok(types::Slot::long(ptr as i64))
  }

  /// `("com/sun/jna/Native", "free", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_free(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let ptr = args.params[0].as_long();
    if ptr != 0 { unsafe { libc::free(ptr as *mut libc::c_void); } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "setMemory", "(Lcom/sun/jna/Pointer;JJJb)V") | ("com/sun/jna/Native", "setMemory", "(Lcom/sun/jna/Pointer;JJJB)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_memory(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // static setMemory(Pointer, long base, long offset, long count, byte value)
    let value = args.params[4].as_int() as i8;
    let count = args.params[3].as_long() as usize;
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let addr = (base + offset) as *mut u8;
    if !addr.is_null() {
      unsafe { std::ptr::write_bytes(addr, value as u8, count); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "getInt", "(Lcom/sun/jna/Pointer;JJ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (base + offset) as *const i32;
    let val = if !addr.is_null() { unsafe { *addr } } else { 0 };
    Ok(types::Slot::int(val))
  }

  /// `("com/sun/jna/Native", "getLong", "(Lcom/sun/jna/Pointer;JJ)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (base + offset) as *const i64;
    let val = if !addr.is_null() { unsafe { *addr } } else { 0 };
    Ok(types::Slot::long(val))
  }

  /// `("com/sun/jna/Native", "setInt", "(Lcom/sun/jna/Pointer;JJI)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let val = args.params[3].as_int();
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (base + offset) as *mut i32;
    if !addr.is_null() { unsafe { *addr = val; } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "setLong", "(Lcom/sun/jna/Pointer;JJJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let val = args.params[3].as_long();
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (base + offset) as *mut i64;
    if !addr.is_null() { unsafe { *addr = val; } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "setPointer", "(Lcom/sun/jna/Pointer;JJJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_pointer(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let val = args.params[3].as_long();
    let offset = args.params[2].as_long();
    let base = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (base + offset) as *mut i64;
    if !addr.is_null() { unsafe { *addr = val; } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "_getPointer", "(J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_pointer(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let addr = args.params[0].as_long();
    let val = if addr != 0 { unsafe { *(addr as *const i64) } } else { 0 };
    Ok(types::Slot::long(val))
  }

  /// `("com/sun/jna/Native", "write", "(Lcom/sun/jna/Pointer;JJ[BII)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_write(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[5].as_int() as usize;
    let src_off = args.params[4].as_int() as usize;
    let buf_ref = args.params[3].as_ref();
    let offset = args.params[2].as_long();
    let peer = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let dest = (peer + offset) as *mut u8;
    if !dest.is_null() {
      let arr = vm!(self, heap).get_array_view(buf_ref)?;
      for i in 0..len {
        let b = arr.get(src_off + i)?.as_int() as u8;
        unsafe { *dest.add(i) = b; }
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "setByte", "(Lcom/sun/jna/Pointer;JJB)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_set_byte(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let val = args.params[3].as_int() as i8;
    let offset = args.params[2].as_long();
    let peer = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (peer + offset) as *mut u8;
    if !addr.is_null() { unsafe { *addr = val as u8; } }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "getByte", "(Lcom/sun/jna/Pointer;JJ)B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_byte(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[2].as_long();
    let peer = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (peer + offset) as *const u8;
    let val = if !addr.is_null() { unsafe { *addr } } else { 0 };
    Ok(types::Slot::int(val as i32))
  }

  /// `("com/sun/jna/Native", "getStringBytes", "(Lcom/sun/jna/Pointer;JJ)[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_get_string_bytes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[2].as_long();
    let peer = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let addr = (peer + offset) as *const i8;
    if !addr.is_null() {
      let cstr = unsafe { std::ffi::CStr::from_ptr(addr) };
      let bytes: Vec<types::Slot> = cstr.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
      let len = bytes.len();
      let arr = vm!(self, heap).alloc_array("B", bytes, len)?;
      return Ok(types::Slot::obj_ref(arr));
    } else {
      return Ok(types::Slot::NULL);
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "read", "(Lcom/sun/jna/Pointer;JJ[BII)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_read(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[5].as_int() as usize;
    let dst_off = args.params[4].as_int() as usize;
    let buf_ref = args.params[3].as_ref();
    let offset = args.params[2].as_long();
    let peer = args.params[1].as_long();
    let _pointer_obj = args.params[0];
    let src = (peer + offset) as *const u8;
    if !src.is_null() {
      let arr = vm!(self, heap).get_array_view(buf_ref)?;
      for i in 0..len {
        let b = unsafe { *src.add(i) };
        arr.set(dst_off + i, types::Slot::int(b as i8 as i32))?;
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "ffi_prep_closure", "(JLcom/sun/jna/Native$ffi_callback;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_ffi_prep_closure(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _callback = args.params[1];
    let _cif = args.params[0].as_long();
    Ok(types::Slot::long(0))
  }

  /// `("com/sun/jna/Native", "ffi_free_closure", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_ffi_free_closure(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _ptr = args.params[0].as_long();
    Ok(types::Slot::NONE)
  }

  /// `("com/sun/jna/Native", "initialize_ffi_type", "(J)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_initialize_ffi_type(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _type_ptr = args.params[0].as_long();
    Ok(types::Slot::int(0))
  }

  /// `( "java/security/AccessController", "ensureMaterializedForStackWalk", "(Ljava/lang/Object;)V", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_access_controller_ensure_materialized_for_stack_walk(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_ensure_materialized_for_stack_walk(args)
  }

  /// `( "java/security/AccessController", "getProtectionDomain", "(Ljava/lang/Class;)Ljava/security/ProtectionDomain;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_access_controller_get_protection_domain(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _class = args.params[0];
    Ok(types::Slot::NULL)
  }

  /// `("java/lang/Shutdown", "beforeHalt", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_shutdown_before_halt(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/Shutdown", "halt0", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_shutdown_halt0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let code = args.params[0].as_int();
    std::process::exit(code);
    Ok(types::Slot::NONE)
  }

  /// `("jdk/internal/vm/ContinuationSupport", "isSupported0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_continuation_support_is_supported0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Ok(types::Slot::int(0))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "realpath0", "(J)[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_realpath0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let path_str = path_cstr.to_string_lossy();
    let resolved = std::fs::canonicalize(path_str.as_ref())
      .map(|p| p.to_string_lossy().into_owned())
      .unwrap_or_else(|_| path_str.to_string());
    let bytes: Vec<types::Slot> = resolved.as_bytes().iter()
      .map(|&b| types::Slot::int(b as i8 as i32)).collect();
    let len = bytes.len();
    let arr = vm!(self, heap).alloc_array("B", bytes, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("java/lang/ProcessEnvironment", "environ", "()[[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_process_environment_environ(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_process_environment_environ()
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "init", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_init(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_unix_native_dispatcher_init()
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "getcwd", "()[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_getcwd(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_getcwd()
  }

  /// `("java/lang/System", "identityHashCode", "(Ljava/lang/Object;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_system_identity_hash_code(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_identity_hash_code(args)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "stat0", "(JLsun/nio/fs/UnixFileAttributes;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_stat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_stat0(args)
  }

  /// `( "jdk/internal/loader/NativeLibraries", "load", "(Ljdk/internal/loader/NativeLibraries$NativeLibraryImpl;Ljava/lang/String;ZZ)Z", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_libraries_load(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_library_load(args)
  }

  /// `( "jdk/internal/jimage/NativeImageBuffer", "getNativeMap", "(Ljava/lang/String;)Ljava/nio/ByteBuffer;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_image_buffer_get_native_map(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_get_native_map(args)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "statvfs0", "(JLsun/nio/fs/UnixFileStoreAttributes;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_statvfs0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let attrs_ref = args.params[1].as_ref();
    let path_addr = args.params[0].as_long() as u64;
    let c_path = vm!(self, nativememory).read_string(path_addr)?;
    let cstr = std::ffi::CString::new(c_path)?;
    let mut buf: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(cstr.as_ptr(), &mut buf) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    let attrs = vm!(self, heap).get_obj_view(attrs_ref)?;
    #[allow(clippy::unnecessary_cast)] // u32 on macOS
    let block_size = buf.f_bsize as i64;
    attrs.put_field("f_frsize", types::Slot::long(block_size))?;
    attrs.put_field("f_blocks", types::Slot::long(buf.f_blocks as i64))?;
    attrs.put_field("f_bfree", types::Slot::long(buf.f_bfree as i64))?;
    attrs.put_field("f_bavail", types::Slot::long(buf.f_bavail as i64))?;
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/BsdNativeDispatcher", "initIDs", "()V")`
  #[cfg(target_os = "macos")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_bsd_native_dispatcher_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // no-op
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/BsdNativeDispatcher", "getfsstat", "()J")`
  #[cfg(target_os = "macos")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_bsd_native_dispatcher_getfsstat(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let nentries = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if nentries <= 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    let bufsize = nentries as usize * std::mem::size_of::<libc::statfs>();
    let buf = unsafe { libc::malloc(bufsize) as *mut libc::statfs };
    if buf.is_null() {
      self.pending_exception = Some(self.alloc_exception_msg("java/lang/OutOfMemoryError", "getfsstat").0); return Ok(types::Slot::NONE);
    }
    let actual = unsafe { libc::getfsstat(buf, bufsize as libc::c_int, libc::MNT_NOWAIT) };
    if actual <= 0 {
      unsafe { libc::free(buf as *mut libc::c_void); }
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    // Pack [buf_ptr, nentries, pos=0] into native memory as 3 longs
    let iter_ptr = unsafe { libc::malloc(24) as *mut i64 };
    unsafe {
      *iter_ptr = buf as i64;
      *iter_ptr.add(1) = actual as i64;
      *iter_ptr.add(2) = 0; // pos
    }
    Ok(types::Slot::long(iter_ptr as i64))
  }

  /// `("sun/nio/fs/BsdNativeDispatcher", "fsstatEntry", "(JLsun/nio/fs/UnixMountEntry;)I")`
  #[cfg(target_os = "macos")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_bsd_native_dispatcher_fsstat_entry(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let entry_ref = args.params[1].as_ref();
    let iter_addr = args.params[0].as_long();
    let iter_ptr = iter_addr as *mut i64;
    let buf = unsafe { *iter_ptr } as *const libc::statfs;
    let nentries = unsafe { *iter_ptr.add(1) } as i32;
    let pos = unsafe { *iter_ptr.add(2) } as i32;
    if pos >= nentries {
      return Ok(types::Slot::int(-1));
    } else {
      let entry = unsafe { &*buf.add(pos as usize) };
      unsafe { *iter_ptr.add(2) = (pos + 1) as i64; }
      // Set name (f_mntfromname)
      let name = unsafe { std::ffi::CStr::from_ptr(entry.f_mntfromname.as_ptr()) };
      let name_bytes: Vec<types::Slot> = name.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
      let name_len = name_bytes.len();
      let name_arr = vm!(self, heap).alloc_array("B", name_bytes, name_len)?;
      vm!(self, heap).get_obj_view(entry_ref)?.put_field("name", types::Slot::obj_ref(name_arr))?;
      // Set dir (f_mntonname)
      let dir = unsafe { std::ffi::CStr::from_ptr(entry.f_mntonname.as_ptr()) };
      let dir_bytes: Vec<types::Slot> = dir.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
      let dir_len = dir_bytes.len();
      let dir_arr = vm!(self, heap).alloc_array("B", dir_bytes, dir_len)?;
      vm!(self, heap).get_obj_view(entry_ref)?.put_field("dir", types::Slot::obj_ref(dir_arr))?;
      // Set fstype (f_fstypename)
      let fstype = unsafe { std::ffi::CStr::from_ptr(entry.f_fstypename.as_ptr()) };
      let fstype_bytes: Vec<types::Slot> = fstype.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
      let fstype_len = fstype_bytes.len();
      let fstype_arr = vm!(self, heap).alloc_array("B", fstype_bytes, fstype_len)?;
      vm!(self, heap).get_obj_view(entry_ref)?.put_field("fstype", types::Slot::obj_ref(fstype_arr))?;
      // Set opts (ro or empty)
      let opts_str = if (entry.f_flags & libc::MNT_RDONLY as u32) != 0 { "ro" } else { "" };
      let opts_bytes: Vec<types::Slot> = opts_str.bytes().map(|b| types::Slot::int(b as i8 as i32)).collect();
      let opts_len = opts_bytes.len();
      let opts_arr = vm!(self, heap).alloc_array("B", opts_bytes, opts_len)?;
      vm!(self, heap).get_obj_view(entry_ref)?.put_field("opts", types::Slot::obj_ref(opts_arr))?;
      // Set dev
      vm!(self, heap).get_obj_view(entry_ref)?.put_field("dev", types::Slot::long(0))?;
      return Ok(types::Slot::int(0));
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/BsdNativeDispatcher", "endfsstat", "(J)V")`
  #[cfg(target_os = "macos")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_bsd_native_dispatcher_endfsstat(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let iter_addr = args.params[0].as_long();
    if iter_addr != 0 {
      let iter_ptr = iter_addr as *mut i64;
      let buf = unsafe { *iter_ptr } as *mut libc::c_void;
      unsafe { libc::free(buf); libc::free(iter_ptr as *mut libc::c_void); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/BsdNativeDispatcher", "getmntonname0", "(J)[B")`
  #[cfg(target_os = "macos")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_bsd_native_dispatcher_getmntonname0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long() as u64;
    let c_path = vm!(self, nativememory).read_string(path_addr)?;
    let cstr = std::ffi::CString::new(c_path)?;
    let mut buf: libc::statfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statfs(cstr.as_ptr(), &mut buf) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    let mntonname = unsafe { std::ffi::CStr::from_ptr(buf.f_mntonname.as_ptr()) };
    let bytes: Vec<types::Slot> = mntonname.to_bytes().iter()
      .map(|&b| types::Slot::int(b as i8 as i32)).collect();
    let len = bytes.len();
    let arr = vm!(self, heap).alloc_array("B", bytes, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("sun/nio/fs/LinuxNativeDispatcher", "setmntent0", "(JJ)J")`
  #[cfg(target_os = "linux")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_native_dispatcher_setmntent0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode_addr = args.params[1].as_long() as u64;
    let path_addr = args.params[0].as_long() as u64;
    let path = std::ffi::CString::new(vm!(self, nativememory).read_string(path_addr)?)?;
    let mode = std::ffi::CString::new(vm!(self, nativememory).read_string(mode_addr)?)?;
    let fp = loop {
      let fp = unsafe { libc::setmntent(path.as_ptr(), mode.as_ptr()) };
      if !fp.is_null() || crate::utils::errno() != libc::EINTR { break fp; }
    };
    if fp.is_null() {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::long(fp as i64))
  }

  /// `("sun/nio/fs/LinuxNativeDispatcher", "getmntent0", "(JLsun/nio/fs/UnixMountEntry;JI)I")`
  #[cfg(target_os = "linux")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_native_dispatcher_getmntent0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let buf_len = args.params[3].as_int();
    let buffer = args.params[2].as_long();
    let entry_ref = args.params[1].as_ref();
    let fp = args.params[0].as_long() as *mut libc::FILE;
    let mut ent: libc::mntent = unsafe { std::mem::zeroed() };
    let m = unsafe {
      libc::getmntent_r(fp, &mut ent, buffer as usize as *mut libc::c_char, buf_len)
    };
    if m.is_null() {
      return Ok(types::Slot::int(-1));
    } else {
      // (field, C string) pairs → UnixMountEntry byte[] fields
      for (field, ptr) in [("name", ent.mnt_fsname), ("dir", ent.mnt_dir),
                           ("fstype", ent.mnt_type), ("opts", ent.mnt_opts)] {
        let s = unsafe { std::ffi::CStr::from_ptr(ptr) };
        let bytes: Vec<types::Slot> = s.to_bytes().iter()
          .map(|&b| types::Slot::int(b as i8 as i32)).collect();
        let len = bytes.len();
        let arr = vm!(self, heap).alloc_array("B", bytes, len)?;
        vm!(self, heap).get_obj_view(entry_ref)?.put_field(field, types::Slot::obj_ref(arr))?;
      }
      return Ok(types::Slot::int(0));
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/LinuxNativeDispatcher", "endmntent", "(J)V")`
  #[cfg(target_os = "linux")]
  #[allow(unused_variables, unreachable_code)]
  fn nat_linux_native_dispatcher_endmntent(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fp = args.params[0].as_long() as *mut libc::FILE;
    unsafe { libc::endmntent(fp); } // always returns 1
    Ok(types::Slot::NONE)
  }

  /// `(_, "rewind", "(J)V") if class_name.ends_with("NativeDispatcher")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_rewind(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fp = args.params[0].as_long() as *mut libc::FILE;
    crate::utils::set_errno(0);
    unsafe { libc::rewind(fp); }
    let saved = crate::utils::errno();
    if unsafe { libc::ferror(fp) } != 0 {
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", saved).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `(_, "getlinelen", "(J)I") if class_name.ends_with("NativeDispatcher")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_getlinelen(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // getline() → line length without NUL, or -1 on EOF.
    let fp = args.params[0].as_long() as *mut libc::FILE;
    let mut line_buf: *mut libc::c_char = std::ptr::null_mut();
    let mut line_size: libc::size_t = 0;
    let res = unsafe { libc::getline(&mut line_buf, &mut line_size, fp) };
    let saved = crate::utils::errno();
    if !line_buf.is_null() {
      unsafe { libc::free(line_buf as *mut libc::c_void); }
    }
    if unsafe { libc::feof(fp) } != 0 {
      return Ok(types::Slot::int(-1));
    } else if res < 0 {
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", saved).0); return Ok(types::Slot::NONE);
    } else {
      return Ok(types::Slot::int(res as i32));
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "open0", "(JII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_open0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_open0(args)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "opendir0", "(J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_opendir0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long() as u64;
    let c_path = vm!(self, nativememory).read_string(path_addr)?;
    let cstr = std::ffi::CString::new(c_path)?;
    let dir = unsafe { libc::opendir(cstr.as_ptr()) };
    if dir.is_null() {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::long(dir as i64))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "closedir", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_closedir(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let dir = args.params[0].as_long();
    if dir != 0 {
      let ret = unsafe { libc::closedir(dir as *mut libc::DIR) };
      if ret != 0 {
        warn!("closedir failed with errno");
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "readdir0", "(J)[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_readdir0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let dir = args.params[0].as_long() as *mut libc::DIR;
    let entry = unsafe { libc::readdir(dir) };
    if entry.is_null() {
      return Ok(types::Slot::NULL);
    } else {
      let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
      let bytes: Vec<types::Slot> = name.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
      let len = bytes.len();
      let arr = vm!(self, heap).alloc_array_primitive("B", bytes, len)?;
      return Ok(types::Slot::obj_ref(arr));
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "strerror", "(I)[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_strerror(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let errno = args.params[0].as_int();
    let msg = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) };
    let bytes: Vec<types::Slot> = msg.to_bytes().iter().map(|&b| types::Slot::int(b as i8 as i32)).collect();
    let len = bytes.len();
    let arr = vm!(self, heap).alloc_array_primitive("B", bytes, len)?;
    Ok(types::Slot::obj_ref(arr))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "lstat0", "(JLsun/nio/fs/UnixFileAttributes;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_lstat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let attrs_ref = args.params[1].as_ref();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let path_str = path_cstr.to_string_lossy();
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::lstat(path_cstr.as_ptr(), &mut stat_buf) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    let attrs = vm!(self, heap).get_obj_view(attrs_ref)?;
    attrs.put_field("st_mode", types::Slot::int(stat_buf.st_mode as i32))?;
    attrs.put_field("st_ino", types::Slot::long(stat_buf.st_ino as i64))?;
    attrs.put_field("st_dev", types::Slot::long(stat_buf.st_dev as i64))?;
    attrs.put_field("st_nlink", types::Slot::int(stat_buf.st_nlink as i32))?;
    attrs.put_field("st_uid", types::Slot::int(stat_buf.st_uid as i32))?;
    attrs.put_field("st_gid", types::Slot::int(stat_buf.st_gid as i32))?;
    attrs.put_field("st_size", types::Slot::long(stat_buf.st_size))?;
    attrs.put_field("st_atime_sec", types::Slot::long(stat_buf.st_atime))?;
    attrs.put_field("st_mtime_sec", types::Slot::long(stat_buf.st_mtime))?;
    attrs.put_field("st_ctime_sec", types::Slot::long(stat_buf.st_ctime))?;
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "fstat0", "(ILsun/nio/fs/UnixFileAttributes;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_fstat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let attrs_ref = args.params[1].as_ref();
    let fd = args.params[0].as_int();
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::fstat(fd, &mut stat_buf) };
    if rc != 0 {
      { let errno = crate::utils::errno(); self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE); }
    }
    let attrs = vm!(self, heap).get_obj_view(attrs_ref)?;
    attrs.put_field("st_mode", types::Slot::int(stat_buf.st_mode as i32))?;
    attrs.put_field("st_ino", types::Slot::long(stat_buf.st_ino as i64))?;
    attrs.put_field("st_dev", types::Slot::long(stat_buf.st_dev as i64))?;
    attrs.put_field("st_nlink", types::Slot::int(stat_buf.st_nlink as i32))?;
    attrs.put_field("st_uid", types::Slot::int(stat_buf.st_uid as i32))?;
    attrs.put_field("st_gid", types::Slot::int(stat_buf.st_gid as i32))?;
    attrs.put_field("st_size", types::Slot::long(stat_buf.st_size))?;
    attrs.put_field("st_atime_sec", types::Slot::long(stat_buf.st_atime))?;
    attrs.put_field("st_mtime_sec", types::Slot::long(stat_buf.st_mtime))?;
    attrs.put_field("st_ctime_sec", types::Slot::long(stat_buf.st_ctime))?;
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "close0", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_close0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd = args.params[0].as_int();
    self.blocking_native(true, || unsafe { libc::close(fd) });
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "read0", "(IJI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_read0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let nbytes = args.params[2].as_int();
    let buf_addr = args.params[1].as_long();
    let fd = args.params[0].as_int();
    let n = self.blocking_native(true, || unsafe { libc::read(fd, buf_addr as *mut libc::c_void, nbytes as usize) });
    Ok(types::Slot::int(n as i32))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "write0", "(IJI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_write0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let nbytes = args.params[2].as_int();
    let buf_addr = args.params[1].as_long();
    let fd = args.params[0].as_int();
    let n = self.blocking_native(true, || unsafe { libc::write(fd, buf_addr as *const libc::c_void, nbytes as usize) });
    Ok(types::Slot::int(n as i32))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "mkdir0", "(JI)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_mkdir0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode = args.params[1].as_int();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::mkdir(path_cstr.as_ptr(), mode as libc::mode_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "rmdir0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_rmdir0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::rmdir(path_cstr.as_ptr()) };
    if rc != 0 {
      { let errno = crate::utils::errno(); self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "unlink0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_unlink0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::unlink(path_cstr.as_ptr()) };
    if rc != 0 {
      { let errno = crate::utils::errno(); self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE); }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "access0", "(JI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_access0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode = args.params[1].as_int();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::access(path_cstr.as_ptr(), mode) };
    // Matches HotSpot UnixNativeDispatcher.c: returns errno on failure, 0 on
    // success — NOT the raw -1. The Java side does `if (errno != 0) throw
    // UnixException(errno)`, so returning -1 yields "Unknown error: -1".
    let result = if rc == -1 { crate::utils::errno() } else { 0 };
    Ok(types::Slot::int(result))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "rename0", "(JJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_rename0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let to_addr = args.params[1].as_long();
    let from_addr = args.params[0].as_long();
    let from_cstr = unsafe { std::ffi::CStr::from_ptr(from_addr as *const i8) };
    let to_cstr = unsafe { std::ffi::CStr::from_ptr(to_addr as *const i8) };
    let rc = unsafe { libc::rename(from_cstr.as_ptr(), to_cstr.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "link0", "(JJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_link0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let new_addr = args.params[1].as_long();
    let old_addr = args.params[0].as_long();
    let old_cstr = unsafe { std::ffi::CStr::from_ptr(old_addr as *const i8) };
    let new_cstr = unsafe { std::ffi::CStr::from_ptr(new_addr as *const i8) };
    let rc = unsafe { libc::link(old_cstr.as_ptr(), new_cstr.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "symlink0", "(JJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_symlink0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let new_addr = args.params[1].as_long();
    let old_addr = args.params[0].as_long();
    let old_cstr = unsafe { std::ffi::CStr::from_ptr(old_addr as *const i8) };
    let new_cstr = unsafe { std::ffi::CStr::from_ptr(new_addr as *const i8) };
    let rc = unsafe { libc::symlink(old_cstr.as_ptr(), new_cstr.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "chmod0", "(JI)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_chmod0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode = args.params[1].as_int();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::chmod(path_cstr.as_ptr(), mode as libc::mode_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "fchmod0", "(II)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_fchmod0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode = args.params[1].as_int();
    let fd = args.params[0].as_int();
    let rc = unsafe { libc::fchmod(fd, mode as libc::mode_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "chown0", "(JII)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_chown0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let gid = args.params[2].as_int();
    let uid = args.params[1].as_int();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::chown(path_cstr.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "lchown0", "(JII)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_lchown0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let gid = args.params[2].as_int();
    let uid = args.params[1].as_int();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::lchown(path_cstr.as_ptr(), uid as libc::uid_t, gid as libc::gid_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "fchown0", "(III)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_fchown0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let gid = args.params[2].as_int();
    let uid = args.params[1].as_int();
    let fd = args.params[0].as_int();
    let rc = unsafe { libc::fchown(fd, uid as libc::uid_t, gid as libc::gid_t) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "dup", "(I)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_dup(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd = args.params[0].as_int();
    let new_fd = unsafe { libc::dup(fd) };
    if new_fd < 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::int(new_fd))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "utimes0", "(JJJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_utimes0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mtime_us = args.params[2].as_long();
    let atime_us = args.params[1].as_long();
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let times = [
      libc::timeval { tv_sec: (atime_us / 1_000_000) as libc::time_t, tv_usec: (atime_us % 1_000_000) as libc::suseconds_t },
      libc::timeval { tv_sec: (mtime_us / 1_000_000) as libc::time_t, tv_usec: (mtime_us % 1_000_000) as libc::suseconds_t },
    ];
    let rc = unsafe { libc::utimes(path_cstr.as_ptr(), times.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "futimens0", "(IJJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_futimens0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mtime_ns = args.params[2].as_long();
    let atime_ns = args.params[1].as_long();
    let fd = args.params[0].as_int();
    let times = [
      libc::timespec { tv_sec: (atime_ns / 1_000_000_000) as libc::time_t, tv_nsec: (atime_ns % 1_000_000_000) },
      libc::timespec { tv_sec: (mtime_ns / 1_000_000_000) as libc::time_t, tv_nsec: (mtime_ns % 1_000_000_000) },
    ];
    let rc = unsafe { libc::futimens(fd, times.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "openat0", "(JJII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_openat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let mode = args.params[3].as_int();
    let flags = args.params[2].as_int();
    let path_addr = args.params[1].as_long();
    let dirfd = args.params[0].as_long() as i32;
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let fd = unsafe { libc::openat(dirfd, path_cstr.as_ptr(), flags, mode as libc::c_uint) };
    if fd < 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::int(fd))
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "unlinkat0", "(JJI)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_unlinkat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let flag = args.params[2].as_int();
    let path_addr = args.params[1].as_long();
    let dirfd = args.params[0].as_long() as i32;
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let rc = unsafe { libc::unlinkat(dirfd, path_cstr.as_ptr(), flag) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "renameat0", "(IJIJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_renameat0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let to_addr = args.params[3].as_long();
    let to_dirfd = args.params[2].as_int();
    let from_addr = args.params[1].as_long();
    let from_dirfd = args.params[0].as_int();
    let from_cstr = unsafe { std::ffi::CStr::from_ptr(from_addr as *const i8) };
    let to_cstr = unsafe { std::ffi::CStr::from_ptr(to_addr as *const i8) };
    let rc = unsafe { libc::renameat(from_dirfd, from_cstr.as_ptr(), to_dirfd, to_cstr.as_ptr()) };
    if rc != 0 {
      let errno = crate::utils::errno();
      self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/fs/UnixNativeDispatcher", "readlink0", "(J)[B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_native_dispatcher_readlink0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let path_addr = args.params[0].as_long();
    let path_cstr = unsafe { std::ffi::CStr::from_ptr(path_addr as *const i8) };
    let path_str = path_cstr.to_string_lossy();
    match std::fs::read_link(path_str.as_ref()) {
      Ok(target) => {
        let target_bytes = target.to_string_lossy().into_owned();
        let bytes: Vec<types::Slot> = target_bytes.as_bytes().iter()
          .map(|&b| types::Slot::int(b as i8 as i32)).collect();
        let len = bytes.len();
        let arr = vm!(self, heap).alloc_array("B", bytes, len)?;
        return Ok(types::Slot::obj_ref(arr));
      }
      Err(_) => {
        let errno = crate::utils::errno();
        self.pending_exception = Some(self.alloc_exception_int("sun/nio/fs/UnixException", errno).0); return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `( "jdk/internal/reflect/DirectMethodHandleAccessor$NativeAccessor", "invoke0", "(Ljava/lang/reflect/Method;Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_direct_method_handle_accessor_native_accessor_invoke0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_invoke0(args)
  }

  /// `("sun/nio/ch/FileKey", "initIDs", "()V") | // Linux FileDispatcherImpl.c init0: caches a fieldID + probes statx — // both irrelevant here (fields by name; no statx use). ("sun/nio/ch/FileDispatcherImpl", "init0", "()V") | // Linux LinuxNativeDispatcher.c init: caches UnixMountEntry fieldIDs. ("sun/nio/fs/LinuxNativeDispatcher", "init", "()V") | ("java/util/zip/Inflater", "initIDs", "()V") | ("java/util/zip/Deflater", "initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_io_util_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // JNI initIDs only caches jfieldIDs in real HotSpot; we resolve fields
    // by name, so it's a no-op.
    self.exec_native_init_ids()
  }

  /// `("sun/nio/ch/FileKey", "init", "(Ljava/io/FileDescriptor;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_key_init(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref();
    let this_ref = args.recv().as_ref();
    let fd = vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int();
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let res = unsafe { libc::fstat(fd, &mut stat_buf) };
    if res < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "fstat failed").0);
      return Ok(types::Slot::NONE);
    }
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    this_obj.put_field("st_dev", types::Slot::long(stat_buf.st_dev as i64))?;
    this_obj.put_field("st_ino", types::Slot::long(stat_buf.st_ino as i64))?;
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/FileKey", "init", "(Ljava/io/FileDescriptor;[J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_key_init_2(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let finfo_ref = self.non_null_ref(args.params[1].as_ref())?;
    let fd_ref = args.params[0].as_ref();
    let fd = vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int();
    let mut stat_buf: libc::stat = unsafe { std::mem::zeroed() };
    let res = loop {
      let r = unsafe { libc::fstat(fd, &mut stat_buf) };
      if r == -1 && crate::utils::errno() == libc::EINTR { continue; }
      break r;
    };
    if res < 0 {
      let msg = std::io::Error::from_raw_os_error(crate::utils::errno()).to_string();
      let msg = msg.split(" (os error").next().filter(|m| !m.is_empty()).unwrap_or("fstat failed").to_string();
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", &msg).0);
      return Ok(types::Slot::NONE);
    }
    let finfo = vm!(self, heap).get_array_view(finfo_ref)?;
    finfo.set(0, types::Slot::long(stat_buf.st_dev as i64))?;
    finfo.set(1, types::Slot::long(stat_buf.st_ino as i64))?;
    Ok(types::Slot::NONE)
  }



  /// `("sun/nio/ch/NativeThread", "init", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_thread_init(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_thread_init()
  }

  /// `("sun/nio/ch/NativeThread", "supportPendingSignals0", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_thread_support_pending_signals0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let supported = !cfg!(target_os = "linux");
    Ok(types::Slot::int(supported as i32))
  }

  /// `("sun/nio/ch/NativeThread", "current0", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_native_thread_current0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_thread_current0()
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "read0", "(Ljava/io/FileDescriptor;JI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_read0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let n = self.blocking_native(true, || unsafe { libc::read(fd, address as *mut libc::c_void, len as usize) });
    let result = convert_return_val(n as i32, true);
    Ok(types::Slot::int(result))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "pread0", "(Ljava/io/FileDescriptor;JIJ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_pread0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_pread0(args)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "readv0", "(Ljava/io/FileDescriptor;JI)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_readv0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let n = self.blocking_native(true, || unsafe { libc::readv(fd, address as *const libc::iovec, len) });
    let result = convert_long_return_val(n as i64, true);
    Ok(types::Slot::long(result))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "write0", "(Ljava/io/FileDescriptor;JI)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_write0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let n = self.blocking_native(true, || unsafe { libc::write(fd, address as *const libc::c_void, len as usize) });
    let result = convert_return_val(n as i32, false);
    Ok(types::Slot::int(result))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "pwrite0", "(Ljava/io/FileDescriptor;JIJ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_pwrite0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[3].as_long();
    let len = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let n = self.blocking_native(true, || unsafe { libc::pwrite(fd, address as *const libc::c_void, len as usize, offset as libc::off_t) });
    let result = convert_return_val(n as i32, false);
    Ok(types::Slot::int(result))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "writev0", "(Ljava/io/FileDescriptor;JI)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_writev0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[2].as_int();
    let address = args.params[1].as_long() as u64;
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let n = self.blocking_native(true, || unsafe { libc::writev(fd, address as *const libc::iovec, len) });
    let result = convert_long_return_val(n as i64, false);
    Ok(types::Slot::long(result))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "seek0", "(Ljava/io/FileDescriptor;J)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_seek0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let offset = args.params[1].as_long();
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let result = if offset < 0 {
      unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) }
    } else {
      unsafe { libc::lseek(fd, offset as libc::off_t, libc::SEEK_SET) }
    };
    // HotSpot handle(): rv >= 0 → return rv; EINTR → IOS_INTERRUPTED; else throw
    if result >= 0 {
      return Ok(types::Slot::long(result as i64));
    } else {
      let errno = crate::utils::errno();
      if errno == libc::EINTR {
        return Ok(types::Slot::long(IOS_INTERRUPTED as i64));
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "lseek failed").0); return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "available0", "(Ljava/io/FileDescriptor;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_available0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd_ref = args.params[0].as_ref();
    let fd = vm!(self, heap).get_obj_view(fd_ref)?.get_field("fd")?.as_int();
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let mut size: i64 = -1;
    if unsafe { libc::fstat(fd, &mut st) } != -1 {
      let mode = st.st_mode & libc::S_IFMT;
      if mode == libc::S_IFCHR || mode == libc::S_IFIFO || mode == libc::S_IFSOCK {
        let mut n: libc::c_int = 0;
        if unsafe { libc::ioctl(fd, libc::FIONREAD, &mut n) } >= 0 {
          return Ok(types::Slot::int(n));
        }
      } else if mode == libc::S_IFREG {
        size = st.st_size;
      }
    }
    // handle(env, -1, "available0 failed")
    let fail = |jt: &mut Self| -> Result<types::Slot> {
      let errno = crate::utils::errno();
      if errno == libc::EINTR {
        return Ok(types::Slot::int(IOS_INTERRUPTED));
      } else {
        let msg = std::io::Error::from_raw_os_error(errno).to_string();
        let msg = msg.split(" (os error").next().unwrap_or(&msg).to_string();
        jt.pending_exception = Some(jt.alloc_exception_msg("java/io/IOException", &msg).0);
      }
      Ok(types::Slot::NONE)
    };
    let position = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) } as i64;
    if position == -1 {
      return fail(self);
    }
    if size < position {
      size = unsafe { libc::lseek(fd, 0, libc::SEEK_END) } as i64;
      if size == -1 || unsafe { libc::lseek(fd, position as libc::off_t, libc::SEEK_SET) } == -1 {
        return fail(self);
      }
    }
    let avail = if position > size { 0 } else { (size - position).min(i32::MAX as i64) as i32 };
    Ok(types::Slot::int(avail))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "force0", "(Ljava/io/FileDescriptor;Z)I") | ("sun/nio/ch/FileDispatcherImpl", "force0", "(Ljava/io/FileDescriptor;Z)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_force0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let metadata = args.params[1].as_int();
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let result = if metadata == 0 {
      // HotSpot UnixFileDispatcherImpl.c: Darwin uses F_FULLFSYNC for a
      // real durable flush; elsewhere fdatasync (data, not metadata).
      #[cfg(target_os = "macos")]
      { unsafe { libc::fcntl(fd, libc::F_FULLFSYNC) } }
      #[cfg(not(target_os = "macos"))]
      { self.blocking_native(true, || unsafe { libc::fdatasync(fd) }) }
    } else {
      self.blocking_native(true, || unsafe { libc::fsync(fd) })
    };
    // HotSpot handle(): rv >= 0 → rv; EINTR → IOS_INTERRUPTED; else throw
    if result >= 0 {
      return Ok(types::Slot::int(result));
    } else {
      let errno = crate::utils::errno();
      if errno == libc::EINTR {
        return Ok(types::Slot::int(IOS_INTERRUPTED));
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Force failed").0); return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/FileDispatcherImpl", "transferTo0", "(Ljava/io/FileDescriptor;JJLjava/io/FileDescriptor;Z)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_dispatcher_impl_transfer_to0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _append = args.params[4].as_int();
    let dst_fd_ref = args.params[3].as_ref();
    let count = args.params[2].as_long();
    let position = args.params[1].as_long();
    let src_fd_ref = args.params[0].as_ref();
    let src_fd = vm!(self, heap).get_obj_view(src_fd_ref)?.get_field("fd")?.as_int();
    let dst_fd = vm!(self, heap).get_obj_view(dst_fd_ref)?.get_field("fd")?.as_int();
    // sendfile signatures differ: Darwin transfers via an in-out byte
    // count (sendfile(fd, s, off, *len, hdtr, flags)); Linux returns the
    // count and advances an offset pointer (sendfile(out, in, *off, cnt)).
    // Both normalize to (result, bytes_transferred).
    #[cfg(target_os = "macos")]
    let (result, num_bytes) = {
      let mut nb: libc::off_t = count as libc::off_t;
      let r = self.blocking_native(true, || unsafe { libc::sendfile(src_fd, dst_fd, position as libc::off_t, &mut nb, std::ptr::null_mut(), 0) });
      (r, nb as i64)
    };
    #[cfg(target_os = "linux")]
    let (result, num_bytes) = {
      let mut off: libc::off_t = position as libc::off_t;
      let r = self.blocking_native(true, || unsafe { libc::sendfile(dst_fd, src_fd, &mut off, count as usize) });
      (if r < 0 { -1 } else { 0 }, if r < 0 { 0 } else { r as i64 })
    };
    let ret = if num_bytes > 0 {
      num_bytes
    } else if result == -1 {
      let errno = crate::utils::errno();
      if errno == libc::EAGAIN { IOS_UNAVAILABLE as i64 }
      else if errno == libc::EINTR { IOS_INTERRUPTED as i64 }
      else { IOS_THROWN as i64 }
    } else { 0i64 };
    Ok(types::Slot::long(ret))
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "truncate0", "(Ljava/io/FileDescriptor;J)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_truncate0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let size = args.params[1].as_long();
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let result = unsafe { libc::ftruncate(fd, size as libc::off_t) };
    if result >= 0 {
      return Ok(types::Slot::int(result));
    } else {
      let errno = crate::utils::errno();
      if errno == libc::EINTR {
        return Ok(types::Slot::int(IOS_INTERRUPTED));
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Truncation failed").0); return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "size0", "(Ljava/io/FileDescriptor;)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_size0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_size0(args)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "lock0", "(Ljava/io/FileDescriptor;ZJJZ)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_lock0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let shared = args.params[4].as_int();
    let size = args.params[3].as_long();
    let position = args.params[2].as_long();
    let block = args.params[1].as_int();
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_whence = libc::SEEK_SET as i16;
    fl.l_start = position as libc::off_t;
    // HotSpot: if size == Long.MAX_VALUE, use 0 (meaning lock to EOF)
    fl.l_len = if size == i64::MAX { 0 } else { size as libc::off_t };
    fl.l_type = (if shared != 0 { libc::F_RDLCK } else { libc::F_WRLCK }) as _;
    let cmd = if block != 0 { libc::F_SETLKW } else { libc::F_SETLK };
    // F_SETLKW blocks until the file lock is acquired — safepoint-safe across
    // it so a contended lock can't deadlock a STW GC. (F_SETLK is
    // non-blocking, but routing both is harmless and keeps one path.)
    let flp = &fl as *const libc::flock;
    let lock_result = self.blocking_native(true, || unsafe { libc::fcntl(fd, cmd, flp) });
    if lock_result < 0 {
      let errno = crate::utils::errno();
      if cmd == libc::F_SETLK && (errno == libc::EAGAIN || errno == libc::EACCES) {
        return Ok(types::Slot::int(-1)); // FileDispatcher.NO_LOCK
      } else if errno == libc::EINTR {
        return Ok(types::Slot::int(2)); // FileDispatcher.INTERRUPTED
      } else {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Lock failed").0); return Ok(types::Slot::NONE);
      }
    } else {
      return Ok(types::Slot::int(0));
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "release0", "(Ljava/io/FileDescriptor;JJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_release0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let size = args.params[2].as_long();
    let position = args.params[1].as_long();
    let fd_ref = args.params[0].as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let mut fl: libc::flock = unsafe { std::mem::zeroed() };
    fl.l_whence = libc::SEEK_SET as i16;
    fl.l_start = position as libc::off_t;
    fl.l_len = if size == i64::MAX { 0 } else { size as libc::off_t };
    fl.l_type = libc::F_UNLCK as _;
    let result = unsafe { libc::fcntl(fd, libc::F_SETLK, &fl) };
    if result < 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Release failed").0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "closeIntFD", "(I)V") | ("sun/nio/ch/FileDispatcherImpl", "closeIntFD", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_close_int_fd(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let fd = args.params[0].as_int();
    if fd != -1 {
      let result = self.blocking_native(true, || unsafe { libc::close(fd) });
      if result < 0 {
        self.pending_exception = Some(self.alloc_exception_msg("java/io/IOException", "Close failed").0); return Ok(types::Slot::NONE);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "allocationGranularity0", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_allocation_granularity0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_allocation_granularity0()
  }

  /// `("sun/nio/ch/UnixFileDispatcherImpl", "setDirect0", "(Ljava/io/FileDescriptor;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unix_file_dispatcher_impl_set_direct0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _fd_ref = args.params[0].as_ref();
    Ok(types::Slot::int(-1))
  }

  /// `( "jdk/internal/reflect/DirectConstructorHandleAccessor$NativeAccessor", "newInstance0", "(Ljava/lang/reflect/Constructor;[Ljava/lang/Object;)Ljava/lang/Object;", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_direct_constructor_handle_accessor_native_accessor_new_instance0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_new_instance0(args)
  }

  /// `( "java/lang/Module", "defineModule0", "(Ljava/lang/Module;ZLjava/lang/String;Ljava/lang/String;[Ljava/lang/Object;)V", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_module_define_module0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_define_module0(args)
  }

  /// `("java/lang/Double", "longBitsToDouble", "(J)D")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_double_long_bits_to_double(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_long_bits_to_double(args)
  }

  /// `("java/lang/Module", "addReads0", "(Ljava/lang/Module;Ljava/lang/Module;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_module_add_reads0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_add_reads0(args)
  }

  /// `("java/lang/Module", "addExportsToAll0", "(Ljava/lang/Module;Ljava/lang/String;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_module_add_exports_to_all0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_add_exports_to_all0(args)
  }

  /// `("java/lang/Module", "addExportsToAllUnnamed0", "(Ljava/lang/Module;Ljava/lang/String;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_module_add_exports_to_all_unnamed0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_add_exports_to_all_unnamed0(args)
  }

  /// `( "java/lang/Module", "addExports0", "(Ljava/lang/Module;Ljava/lang/String;Ljava/lang/Module;)V", )`
  #[allow(unused_variables, unreachable_code)]
  fn nat_module_add_exports0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_add_exports0(args)
  }

  /// `("java/io/FileOutputStream", "initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_output_stream_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_fileoutputstream_initids()
  }

  /// `("java/io/FileOutputStream", "open0", "(Ljava/lang/String;Z)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_output_stream_open0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let [name_ref, this_ref] = self.init_class_with("java/io/FileDescriptor", [args.params[0].as_ref(), args.recv().as_ref()])?;
    let append = args.params[1].as_int();
    let path = vm!(self, heap).get_string(name_ref)?;
    let flags = if append != 0 {
      libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND
    } else {
      libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC
    };
    let cstr = std::ffi::CString::new(path.clone())?;
    let this = self.gc_root(this_ref);
    let fd = self.blocking_native(true, || unsafe { libc::open(cstr.as_ptr(), flags, 0o644) });
    let this_ref = this.get();
    if fd < 0 {
      // HotSpot throws FileNotFoundException (a subclass of IOException) with
      // "<path> (<strerror>)" — callers catch FNFE specifically.
      let msg = format!("{} ({})", path, std::io::Error::last_os_error());
      self.pending_exception = Some(self.alloc_exception_msg("java/io/FileNotFoundException", &msg).0); return Ok(types::Slot::NONE);
    }
    let fd_obj_ref = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/io/FileDescriptor")?;
    vm!(self, heap).get_obj_view(fd_obj_ref)?.put_field("fd", types::Slot::int(fd))?;
    vm!(self, heap).get_obj_view(this_ref)?.put_field("fd", types::Slot::obj_ref(fd_obj_ref))?;
    Ok(types::Slot::NONE)
  }

  /// `("java/io/FileOutputStream", "writeBytes", "([BIIZ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_output_stream_write_bytes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_fileoutputstream_write_bytes(args)
  }

  /// `("java/io/FileOutputStream", "write", "(IZ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_file_output_stream_write(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_fileoutputstream_write(args)
  }

  /// `("java/io/RandomAccessFile", "open0", "(Ljava/lang/String;I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_open0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let [name_ref, this_ref] = self.init_class_with("java/io/FileDescriptor", [args.params[0].as_ref(), args.recv().as_ref()])?;
    let mode = args.params[1].as_int();
    let path = vm!(self, heap).get_string(name_ref)?;
    // Java mode constants: O_RDONLY=1, O_RDWR=2, O_SYNC=4, O_DSYNC=8
    let flags = if (mode & 1) != 0 {
      libc::O_RDONLY
    } else {
      let mut f = libc::O_RDWR | libc::O_CREAT;
      if (mode & 4) != 0 { f |= libc::O_SYNC; }
      if (mode & 8) != 0 { f |= libc::O_DSYNC; }
      f
    };
    let cstr = std::ffi::CString::new(path.clone())?;
    let this = self.gc_root(this_ref);
    let fd = self.blocking_native(true, || unsafe { libc::open(cstr.as_ptr(), flags, 0o644) });
    let this_ref = this.get();
    if fd < 0 {
      let msg = format!("{} ({})", path, std::io::Error::last_os_error());
      self.pending_exception = Some(self.alloc_exception_msg("java/io/FileNotFoundException", &msg).0); return Ok(types::Slot::NONE);
    }
    // Reject directories (HotSpot: a dir opens on Unix but is not a valid
    // RandomAccessFile target) → FileNotFoundException.
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut st) } == 0
      && (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
    {
      self.blocking_native(true, || unsafe { libc::close(fd) });
      self.pending_exception = Some(self.alloc_exception_msg("java/io/FileNotFoundException", &format!("{} (Is a directory)", path)).0); return Ok(types::Slot::NONE);
    }
    let fd_obj_ref = vm!(self, heap).alloc_obj(vm_mut!(self, class_loader), "java/io/FileDescriptor")?;
    vm!(self, heap).get_obj_view(fd_obj_ref)?.put_field("fd", types::Slot::int(fd))?;
    vm!(self, heap).get_obj_view(this_ref)?.put_field("fd", types::Slot::obj_ref(fd_obj_ref))?;
    Ok(types::Slot::NONE)
  }

  /// `("java/io/RandomAccessFile", "initIDs", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_init_i_ds(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // no-op
    Ok(types::Slot::NONE)
  }

  /// `("java/io/RandomAccessFile", "length0", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_length0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this_obj.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let len = unsafe {
      let cur = libc::lseek(fd, 0, libc::SEEK_CUR);
      let end = libc::lseek(fd, 0, libc::SEEK_END);
      libc::lseek(fd, cur, libc::SEEK_SET);
      end
    };
    Ok(types::Slot::long(len))
  }

  /// `("java/io/RandomAccessFile", "setLength0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_set_length0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[0].as_long();
    let this_ref = args.recv().as_ref();
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this_obj.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    unsafe {
      libc::ftruncate(fd, len as libc::off_t);
      // JDK contract (RandomAccessFile.c): if the file pointer is now past
      // the new EOF, move it back to newLength. getFilePointer reads the fd
      // position via lseek, so seek explicitly.
      let pos = libc::lseek(fd, 0, libc::SEEK_CUR);
      if pos > len as libc::off_t {
        libc::lseek(fd, len as libc::off_t, libc::SEEK_SET);
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/io/RandomAccessFile", "getFilePointer", "()J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_get_file_pointer(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this_obj.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    let pos = unsafe { libc::lseek(fd, 0, libc::SEEK_CUR) };
    Ok(types::Slot::long(pos))
  }

  /// `("java/io/RandomAccessFile", "seek0", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_seek0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let pos = args.params[0].as_long();
    let this_ref = args.recv().as_ref();
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    let fd_ref = this_obj.get_field("fd")?.as_ref();
    let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
    let fd = fd_obj.get_field("fd")?.as_int();
    unsafe { libc::lseek(fd, pos, libc::SEEK_SET); }
    Ok(types::Slot::NONE)
  }

  /// `("java/io/RandomAccessFile", "writeBytes0", "([BII)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_write_bytes0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.io_write_bytes(args.recv().as_ref(), args.params[0].as_ref(), args.params[1].as_int(), args.params[2].as_int())
  }

  /// `("java/io/RandomAccessFile", "readBytes0", "([BII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_read_bytes0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.io_read_bytes(args.recv().as_ref(), args.params[0].as_ref(), args.params[1].as_int(), args.params[2].as_int())
  }

  /// `("java/io/RandomAccessFile", "read0", "()I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_read0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.io_read_single(args.recv().as_ref())
  }

  /// `("java/io/RandomAccessFile", "write0", "(I)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_write0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.io_write_single(args.recv().as_ref(), args.params[0].as_int())
  }

  /// `("java/io/RandomAccessFile", "close0", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_random_access_file_close0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let this_ref = args.recv().as_ref();
    let this_obj = vm!(self, heap).get_obj_view(this_ref)?;
    if let Ok(slot) = this_obj.get_field("fd") {
      let fd_ref = slot.as_ref();
      if fd_ref != 0 {
        let fd_obj = vm!(self, heap).get_obj_view(fd_ref)?;
        let fd = fd_obj.get_field("fd")?.as_int();
        if fd > 2 { self.blocking_native(true, || unsafe { libc::close(fd) }); }
      }
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/net/Inet6AddressImpl", "getLocalHostName", "()Ljava/lang/String;") | ("java/net/Inet4AddressImpl", "getLocalHostName", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_inet6_address_impl_get_local_host_name(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _this = args.recv();
    let hostname = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), "localhost")?;
    Ok(types::Slot::obj_ref(hostname))
  }

  /// `("java/net/Inet6AddressImpl", "lookupAllHostAddr", "(Ljava/lang/String;I)[Ljava/net/InetAddress;") | ("java/net/Inet4AddressImpl", "lookupAllHostAddr", "(Ljava/lang/String;I)[Ljava/net/InetAddress;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_inet6_address_impl_lookup_all_host_addr(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_lookup_all_host_addr(args)
  }

  /// `("java/io/ObjectStreamClass", "initNative", "()V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_stream_class_init_native(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // no-op
    Ok(types::Slot::NONE)
  }

  /// `("java/io/ObjectStreamClass", "hasStaticInitializer", "(Ljava/lang/Class;)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_object_stream_class_has_static_initializer(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let class_ref = args.params[0].as_ref();
    let has = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?
      .get_methods().iter().any(|m| m.get_name() == "<clinit>");
    Ok(types::Slot::int(if has { 1 } else { 0 }))
  }

  /// `("java/lang/reflect/Array", "newArray", "(Ljava/lang/Class;I)Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_new_array(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_array_newarray(args)
  }

  /// `("java/lang/reflect/Array", "multiNewArray", "(Ljava/lang/Class;[I)Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_multi_new_array(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_array_multinewarray(args)
  }

  /// `("java/lang/reflect/Array", "getLength", "(Ljava/lang/Object;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_length(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let obj_ref = args.params[0].as_ref();
    if obj_ref == 0 {
      self.pending_exception = Some(self.alloc_exception_msg("java/lang/IllegalArgumentException", "not an array").0); return Ok(types::Slot::NONE);
    }
    if let Ok(array) = vm!(self, heap).get_array_view(obj_ref) {
      let len = array.len() as i32;
      return Ok(types::Slot::int(len));
    } else {
      self.pending_exception = Some(self.alloc_exception_msg("java/lang/IllegalArgumentException", "not an array").0); return Ok(types::Slot::NONE);
    }
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/reflect/Array", "get", "(Ljava/lang/Object;I)Ljava/lang/Object;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    match self.array_reflect_get(arr_ref, index, false)? {
      Some((value, elem)) => self.box_value(value, elem),
      None => Ok(types::Slot::NONE),
    }
  }

  /// `("java/lang/reflect/Array", "getBoolean", "(Ljava/lang/Object;I)Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_boolean(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Boolean)
  }

  /// `("java/lang/reflect/Array", "getByte", "(Ljava/lang/Object;I)B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_byte(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Byte)
  }

  /// `("java/lang/reflect/Array", "getChar", "(Ljava/lang/Object;I)C")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_char(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Char)
  }

  /// `("java/lang/reflect/Array", "getShort", "(Ljava/lang/Object;I)S")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_short(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Short)
  }

  /// `("java/lang/reflect/Array", "getInt", "(Ljava/lang/Object;I)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_int(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Int)
  }

  /// `("java/lang/reflect/Array", "getLong", "(Ljava/lang/Object;I)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Long)
  }

  /// `("java/lang/reflect/Array", "getFloat", "(Ljava/lang/Object;I)F")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_float(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Float)
  }

  /// `("java/lang/reflect/Array", "getDouble", "(Ljava/lang/Object;I)D")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_get_double(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.array_reflect_get_prim(args.params[0].as_ref(), args.params[1].as_int(), types::ElemType::Double)
  }

  /// `("java/lang/reflect/Array", "set", "(Ljava/lang/Object;ILjava/lang/Object;)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_set(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let value = args.params[2];
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    self.array_reflect_set(arr_ref, index, value)?;
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/reflect/Array", "setBoolean", "(Ljava/lang/Object;IZ)V") | ("java/lang/reflect/Array", "setByte", "(Ljava/lang/Object;IB)V") | ("java/lang/reflect/Array", "setChar", "(Ljava/lang/Object;IC)V") | ("java/lang/reflect/Array", "setShort", "(Ljava/lang/Object;IS)V") | ("java/lang/reflect/Array", "setInt", "(Ljava/lang/Object;II)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_set_boolean(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let prim = args.params[2].as_int();
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    self.array_reflect_set_prim(arr_ref, index, types::Slot::int(prim), 'I')?;
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/reflect/Array", "setLong", "(Ljava/lang/Object;IJ)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_set_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let prim = args.params[2].as_long();
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    self.array_reflect_set_prim(arr_ref, index, types::Slot::long(prim), 'J')?;
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/reflect/Array", "setFloat", "(Ljava/lang/Object;IF)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_set_float(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let prim = args.params[2].as_float();
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    self.array_reflect_set_prim(arr_ref, index, types::Slot::float(prim), 'F')?;
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/reflect/Array", "setDouble", "(Ljava/lang/Object;ID)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_array_set_double(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let prim = args.params[2].as_double();
    let index = args.params[1].as_int();
    let arr_ref = args.params[0].as_ref();
    self.array_reflect_set_prim(arr_ref, index, types::Slot::double(prim), 'D')?;
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/String", "intern", "()Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_string_intern(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_native_string_intern(args)
  }

  /// `("java/util/zip/CRC32", "update", "(II)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_crc32_update(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // update(crc, b): fold a single byte into the running CRC-32.
    let b = args.params[1].as_int() as u8;
    let crc_in = args.params[0].as_int() as u32;
    let crc = !crc32_table(!crc_in, b);
    Ok(types::Slot::int(crc as i32))
  }

  /// `("java/util/zip/CRC32", "updateBytes0", "(I[BII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_crc32_update_bytes0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[3].as_int() as usize;
    let off = args.params[2].as_int() as usize;
    let arr_ref = args.params[1].as_ref();
    let crc_in = args.params[0].as_int() as u32;
    let arr = vm!(self, heap).get_array_view(arr_ref)?;
    let mut crc = !crc_in;
    for i in off..(off + len) {
      let b = arr.get(i)?.as_int() as u8;
      crc = crc32_table(crc, b);
    }
    let result = !crc;
    Ok(types::Slot::int(result as i32))
  }

  /// `("java/util/zip/CRC32", "updateByteBuffer0", "(IJII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_crc32_update_byte_buffer0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[3].as_int() as usize;
    let off = args.params[2].as_int() as usize;
    let addr = args.params[1].as_long() as usize;
    let crc_in = args.params[0].as_int() as u32;
    let mut crc = !crc_in;
    for i in 0..len {
      let b = unsafe { *((addr + off + i) as *const u8) };
      crc = crc32_table(crc, b);
    }
    let result = !crc;
    Ok(types::Slot::int(result as i32))
  }

  /// `("jdk/internal/perf/Perf", "createLong", "(Ljava/lang/String;IIJ)Ljava/nio/ByteBuffer;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_perf_create_long(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let value = args.params[3].as_long();
    let _units = args.params[2].as_int();
    let _variability = args.params[1].as_int();
    let _name_ref = args.params[0].as_ref();
    let _this = args.recv().as_ref();
    let addr = vm!(self, nativememory).alloc(8)?;
    unsafe { *(addr as *mut i64) = value; }
    let bb_obj_ref = self.new_instance("java/nio/DirectByteBuffer")?;
    let bb = vm!(self, heap).get_obj_view(bb_obj_ref)?;
    bb.put_field("address", types::Slot::long(addr as i64))?;
    bb.put_field("capacity", types::Slot::int(8))?;
    bb.put_field("limit", types::Slot::int(8))?;
    Ok(types::Slot::obj_ref(bb_obj_ref))
  }

  /// `("java/util/zip/Adler32", "update", "(II)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_adler32_update(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let b = args.params[1].as_int() as u8;
    let adler = args.params[0].as_int() as u32;
    let result = adler32_update(adler, &[b]);
    Ok(types::Slot::int(result as i32))
  }

  /// `("java/util/zip/Adler32", "updateBytes", "(I[BII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_adler32_update_bytes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[3].as_int() as usize;
    let off = args.params[2].as_int() as usize;
    let arr_ref = args.params[1].as_ref();
    let adler = args.params[0].as_int() as u32;
    let arr = vm!(self, heap).get_array_view(arr_ref)?;
    let mut bytes = Vec::with_capacity(len);
    for i in off..(off + len) {
      bytes.push(arr.get(i)?.as_int() as u8);
    }
    let result = adler32_update(adler, &bytes);
    Ok(types::Slot::int(result as i32))
  }

  /// `("java/util/zip/Adler32", "updateByteBuffer", "(IJII)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_adler32_update_byte_buffer(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let len = args.params[3].as_int() as usize;
    let off = args.params[2].as_int() as usize;
    let addr = args.params[1].as_long() as usize;
    let adler = args.params[0].as_int() as u32;
    let mut bytes = Vec::with_capacity(len);
    for i in 0..len {
      bytes.push(unsafe { *((addr + off + i) as *const u8) });
    }
    let result = adler32_update(adler, &bytes);
    Ok(types::Slot::int(result as i32))
  }

  /// `("java/util/zip/Deflater", "init", "(IIZ)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_deflater_init(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // static: init(level, strategy, nowrap)
    let nowrap = args.params[2].as_int() != 0;
    let strategy = args.params[1].as_int();
    let level = args.params[0].as_int();
    let handle = crate::native::zip::deflater_init(level, strategy, nowrap);
    Ok(types::Slot::long(handle))
  }

  /// `("java/util/zip/Inflater", "init", "(Z)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_inflater_init(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // static: init(nowrap)
    let nowrap = args.params[0].as_int() != 0;
    let handle = crate::native::zip::inflater_init(nowrap);
    Ok(types::Slot::long(handle))
  }

  /// `("java/util/zip/Deflater", "deflateBytesBytes", "(J[BII[BIIII)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_deflater_deflate_bytes_bytes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_zip_deflate_bytes_bytes(args)
  }

  /// `("java/util/zip/Inflater", "inflateBytesBytes", "(J[BII[BII)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_inflater_inflate_bytes_bytes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    self.exec_zip_inflate_bytes_bytes(args)
  }

  /// `("java/util/zip/Deflater", "getAdler", "(J)I") | ("java/util/zip/Inflater", "getAdler", "(J)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_deflater_get_adler(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let handle = args.params[0].as_long();
    Ok(types::Slot::int(crate::native::zip::get_adler(handle)))
  }

  /// `("java/util/zip/Deflater", "reset", "(J)V") | ("java/util/zip/Inflater", "reset", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_deflater_reset(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let handle = args.params[0].as_long();
    crate::native::zip::reset(handle);
    Ok(types::Slot::NONE)
  }

  /// `("java/util/zip/Deflater", "end", "(J)V") | ("java/util/zip/Inflater", "end", "(J)V")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_deflater_end(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let handle = args.params[0].as_long();
    crate::native::zip::end(handle);
    Ok(types::Slot::NONE)
  }

  /// `("java/lang/StackStreamFactory", "checkStackWalkModes", "()Z")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_stack_stream_factory_check_stack_walk_modes(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // Stack walking modes check — return true (modes are valid)
    Ok(types::Slot::int(true as i32))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getIntAt0", "(Ljava/lang/Object;I)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_int_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let cp_entry = class.resolve_index(index)?;
    let val = match cp_entry.get_info() {
      CpInfoInfoEnum::Integer(info) => info.int(),
      _ => return Err(eyre!("Wrong type at constant pool index {}", index)),
    };
    Ok(types::Slot::int(val))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getDoubleAt0", "(Ljava/lang/Object;I)D")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_double_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let cp_entry = class.resolve_index(index)?;
    let val = match cp_entry.get_info() {
      CpInfoInfoEnum::Double(info) => f64::from_bits(info.value()),
      _ => return Err(eyre!("Wrong type at constant pool index {}", index)),
    };
    Ok(types::Slot::double(val))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getFloatAt0", "(Ljava/lang/Object;I)F")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_float_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let cp_entry = class.resolve_index(index)?;
    let val = match cp_entry.get_info() {
      CpInfoInfoEnum::Float(info) => info.float(),
      _ => return Err(eyre!("Wrong type at constant pool index {}", index)),
    };
    Ok(types::Slot::float(val))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getLongAt0", "(Ljava/lang/Object;I)J")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_long_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let cp_entry = class.resolve_index(index)?;
    let val = match cp_entry.get_info() {
      CpInfoInfoEnum::Long(info) => info.value() as i64,
      _ => return Err(eyre!("Wrong type at constant pool index {}", index)),
    };
    Ok(types::Slot::long(val))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getStringAt0", "(Ljava/lang/Object;I)Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_string_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let utf8 = class.resolve_string_from_cp(index)
      .or_else(|_| class.resolve_name(index))
      .unwrap_or_else(|_| format!("CP#{}", index));
    let str_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &utf8)?;
    Ok(types::Slot::obj_ref(str_ref))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getTagAt0", "(Ljava/lang/Object;I)B")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_tag_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let tag = match class.resolve_index(index) {
      Ok(entry) => match entry.get_info() {
        CpInfoInfoEnum::Utf8(_) => 1,
        CpInfoInfoEnum::Integer(_) => 3,
        CpInfoInfoEnum::Float(_) => 4,
        CpInfoInfoEnum::Long(_) => 5,
        CpInfoInfoEnum::Double(_) => 6,
        CpInfoInfoEnum::Class(_) => 7,
        CpInfoInfoEnum::String(_) => 8,
        CpInfoInfoEnum::Methodref(_) => 10,
        CpInfoInfoEnum::NameAndType(_) => 12,
        _ => 0,
      },
      Err(_) => 0,
    };
    Ok(types::Slot::int(tag))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getSize0", "(Ljava/lang/Object;)I")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_size0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    let size = class.get_cp_size();
    Ok(types::Slot::int(size as i32))
  }

  /// `("jdk/internal/reflect/ConstantPool", "getUTF8At0", "(Ljava/lang/Object;I)Ljava/lang/String;")`
  #[allow(unused_variables, unreachable_code)]
  fn nat_constant_pool_get_utf8_at0(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    let index = args.params[1].as_int() as u16;
    let _cp_obj = args.params[0];
    let this_ref = args.recv().as_ref();
    let cp_inst = vm!(self, heap).get_obj_view(this_ref)?;
    let class_ref = cp_inst.get_field("constantPoolOop")?.as_ref();
    let class = vm!(self, heap).mirror_class(vm_mut!(self, class_loader), class_ref)?;
    // resolve_name handles UTF8 directly; for other types we need the string representation
    let utf8 = class.resolve_name(index)
      .or_else(|_| class.resolve_class_name(index))
      .unwrap_or_else(|_| format!("CP#{}", index));
    let str_ref = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &utf8)?;
    Ok(types::Slot::obj_ref(str_ref))
  }

  /// `("jdk/internal/misc/Unsafe", _, _)`
  #[allow(unused_variables, unreachable_code)]
  fn nat_unsafe(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    Err(Self::native_miss(class_name, name, type_str))
  }

  /// `_`
  #[allow(unused_variables, unreachable_code)]
  fn nat_any_3(&mut self, args: &crate::native::native_args::NativeArgs, class_name: &str, name: &str, type_str: &str) -> Result<types::Slot> {
    // NativeLookup::lookup: no library that was loaded has it.
    if may_be_in_a_library(class_name) {
      let message = format!("'{}'", crate::runtime::jni::external_method_name(class_name, name, type_str));
      return Err(self.alloc_exception_msg("java/lang/UnsatisfiedLinkError", &message).into());
    }
    let method = [class_name, name, type_str].map(crate::runtime::frame::pool_str);
    if let Some(result) = self.try_jni_dispatch(method, args, class_name, type_str)? {
      return Ok(result);
    }
    eprintln!("[NATIVE_MISS] {} {} {}", class_name, name, type_str);
    Err(eyre!(errors::InternalError::NativeNotImplemented(
      format!("Unknown {}", class_name),
      name.to_owned(),
      type_str.to_owned()
    )))
  }

  /// Call a native bound in a System.load'ed library (JNI): `None` if no
  /// loaded library exports its symbol.
  fn try_jni_dispatch(
    &mut self,
    method: [*const str; 3],
    args: &crate::native::native_args::NativeArgs,
    class_name: &str,
    descriptor: &str,
  ) -> Result<Option<types::Slot>> {
    use crate::runtime::{jni, jni_handles};
    let Some(function) = vm!(self, nativelibs).function_of(method) else { return Ok(None) };
    let result_type = descriptor.as_bytes()[descriptor.rfind(')').unwrap() + 1];
    let (mut types, mut values) = (vec![b'L'; 2], vec![jni::jni_env() as u64]);
    types.extend(jni::parameter_types(descriptor));
    let result = jni::call_native(self, |jvm| {
      // The arguments first: getting the mirror can make one.
      let params: Vec<u64> = args.params.iter().zip(&types[2..])
        .map(|(v, ty)| if matches!(ty, b'L' | b'[') { jvm.jni_handles.make(v.as_ref()) } else { v.0 }).collect();
      let receiver = match args.receiver {
        Some(r) => r,
        None => vm!(jvm, heap).alloc_class_obj(vm_mut!(jvm, class_loader), class_name)?,
      };
      values.push(jvm.jni_handles.make(receiver));
      values.extend(params);
      Ok(values)
    }, |values| unsafe { crate::native::foreign::call_jni(function, &types, &values, result_type) },
    |result| result.map(|result| match result_type {
      // Of a small type only that many bits are defined.
      b'V' => types::Slot::NONE,
      b'Z' => types::Slot::int((result as u8 != 0) as i32),
      b'B' => types::Slot::int(result as i8 as i32),
      b'C' => types::Slot::int(result as u16 as i32),
      b'S' => types::Slot::int(result as i16 as i32),
      b'I' => types::Slot::int(result as i32),
      b'J' | b'D' => types::Slot(result),
      b'F' => types::Slot(result as u32 as u64),
      // SAFETY: a jobject.
      _ => types::Slot::obj_ref(unsafe { jni_handles::resolve(result) }),
    }))??;
    Ok(Some(if self.has_pending() { types::Slot::NONE } else { result }))
  }

  fn jna_extract_native_arg(&self, r: ju4) -> Option<u64> {
    let obj = vm!(self, heap).get_obj_view(r).ok()?;
    let classname = obj.get_classname().to_owned();

    // 1. Boxed Integer/Long/Boolean — "value" field holds the numeric payload
    if classname.contains("Integer") || classname.contains("Long")
      || classname.contains("Boolean") || classname.contains("Short")
      || classname.contains("Byte") || classname.contains("Float")
      || classname.contains("Double")
    {
      if let Ok(v) = obj.get_field("value") {
        return Some(v.as_long() as u64);
      }
    }

    // 2. Direct Pointer subclass (Memory, etc.) — has "peer" field
    if let Ok(v) = obj.get_field("peer") {
      let p = v.as_long();
      if p == 0 { return None; }
      return Some(p as u64);
    }

    // 3. Structure — "memory" field → Pointer with "peer"
    if let Ok(slot) = obj.get_field("memory") {
      let ptr_ref = slot.as_ref();
      if ptr_ref != 0 {
        if let Ok(ptr_obj) = vm!(self, heap).get_obj_view(ptr_ref) {
          if let Ok(v) = ptr_obj.get_field("peer") {
            let p = v.as_long();
            if p == 0 { return None; }
            return Some(p as u64);
          }
        }
      }
    }

    // 4. PointerType (IntByReference, etc.) — "pointer" field → Pointer with "peer"
    if let Ok(slot) = obj.get_field("pointer") {
      let ptr_ref = slot.as_ref();
      if ptr_ref != 0 {
        if let Ok(ptr_obj) = vm!(self, heap).get_obj_view(ptr_ref) {
          if let Ok(v) = ptr_obj.get_field("peer") {
            let p = v.as_long();
            if p == 0 { return None; }
            return Some(p as u64);
          }
        }
      }
    }

    // 5. Fallback: try "value" for unknown boxed types
    if let Ok(v) = obj.get_field("value") {
      return Some(v.as_long() as u64);
    }

    None
  }

  fn jna_array_to_native_ptr(&self, r: ju4) -> Option<u64> {
    if let Ok(arr) = vm!(self, heap).get_array_view(r) {
      let elems = arr.iter();
      if elems.len() == 0 { return None; }
      let classname = arr.get_classname();
      if classname == "[C" {
        let ptr = unsafe { libc::malloc(elems.len() * 2) as *mut u16 };
        if ptr.is_null() { return None; }
        for (i, e) in elems.enumerate() {
          let ch = e.as_int() as u16;
          unsafe { *ptr.add(i) = ch; }
        }
        Some(ptr as u64)
      } else {
        let ptr = unsafe { libc::malloc(elems.len()) as *mut u8 };
        if ptr.is_null() { return None; }
        for (i, e) in elems.enumerate() {
          let b = e.as_int() as u8;
          unsafe { *ptr.add(i) = b; }
        }
        Some(ptr as u64)
      }
    } else {
      self.jna_extract_native_arg(r)
    }
  }

  /// HotSpot `JavaThread::is_interrupted(true)`: read the current thread's
  /// `Thread.interrupted` field and, if set, clear it and return true. Used by
  /// the blocking natives (sleepNanos0, Object.wait0) to throw
  /// InterruptedException at entry when the flag is already set — matching
  /// JVM_SleepNanos and ObjectMonitor::wait, which both call is_interrupted(true)
  /// up front. (interrupt() itself is bytecode that sets the field; interrupt0
  /// is only the VM-wakeup hook, a no-op for us.)
  fn check_and_clear_interrupt(&mut self) -> bool {
    let t = self.thread_obj.as_ref();
    if t == 0 { return false; }
    let obj = match vm!(self, heap).get_obj_view(t) { Ok(o) => o, Err(_) => return false };
    let was = obj.get_field("interrupted").map(|s| s.as_int() != 0).unwrap_or(false);
    if was {
      let _ = obj.put_field("interrupted", types::Slot::int(0));
    }
    was
  }

  /// Read the interrupt flag WITHOUT clearing it (HotSpot is_interrupted(false)).
  /// Used inside blocking loops where interruption has precedence over timeout
  /// but the flag must survive until the throw site clears it.
  fn peek_interrupt(&mut self) -> bool {
    let t = self.thread_obj.as_ref();
    if t == 0 { return false; }
    match vm!(self, heap).get_obj_view(t) {
      Ok(o) => o.get_field("interrupted").map(|s| s.as_int() != 0).unwrap_or(false),
      Err(_) => false,
    }
  }

  /// HotSpot java_lang_Thread::set_thread_status — write the JVMTI status into
  /// this thread's FieldHolder.threadStatus around a blocking native, so
  /// Thread.getState() observes WAITING/TIMED_WAITING while the thread is in
  /// park/wait/sleep and RUNNABLE after. Tests (and real code) spin on
  /// getState()==WAITING to know a target thread has actually blocked — e.g.
  /// JUC ReadersUnlockAfterWriteUnlock's awaitWaitState loops forever if a
  /// parked thread still reports RUNNABLE. Values 1:1 with javaThreadStatus.hpp.
  /// Returns the status before, which JavaThreadStatusChanger restores.
  pub(crate) fn set_thread_status(&mut self, status: i32) -> i32 {
    let mut old = 0;
    let t = self.thread_obj.as_ref();
    if t == 0 { return old; }
    if let Ok(obj) = vm!(self, heap).get_obj_view(t) {
      if let Ok(holder) = obj.get_field("holder") {
        if holder.as_ref() != 0 {
          if let Ok(h) = vm!(self, heap).get_obj_view(holder.as_ref()) {
            old = h.get_field("threadStatus").map_or(0, |s| s.as_int());
            let _ = h.put_field("threadStatus", types::Slot::int(status));
          }
        }
      }
    }
    old
  }
}

/// JVMTI thread-status values (javaThreadStatus.hpp, 1:1 HotSpot).
pub(crate) mod java_thread_status {
  pub const RUNNABLE: i32 = 0x0001 + 0x0004;                     // ALIVE + RUNNABLE
  pub const TERMINATED: i32 = 0x0002;
  pub const SLEEPING: i32 = 0x0001 + 0x0080 + 0x0020 + 0x0040;   // ALIVE+WAITING+TIMED+SLEEPING
  pub const IN_OBJECT_WAIT: i32 = 0x0001 + 0x0080 + 0x0010 + 0x0100;       // wait()
  pub const IN_OBJECT_WAIT_TIMED: i32 = 0x0001 + 0x0080 + 0x0020 + 0x0100; // wait(ms)
  pub const BLOCKED_ON_MONITOR_ENTER: i32 = 0x0001 + 0x0400;               // entering a synchronized block
  pub const PARKED: i32 = 0x0001 + 0x0080 + 0x0010 + 0x0200;               // park()
  pub const PARKED_TIMED: i32 = 0x0001 + 0x0080 + 0x0020 + 0x0200;         // parkNanos
}

// IOStatus constants matching sun/nio/ch/IOStatus (same values as HotSpot)
const IOS_EOF: i32 = -1;
const IOS_UNAVAILABLE: i32 = -2;
const IOS_INTERRUPTED: i32 = -3;
const IOS_THROWN: i32 = -5;

// Matches HotSpot's convertReturnVal in IOUtil.c exactly
fn convert_return_val(n: i32, reading: bool) -> i32 {
  if n > 0 { return n; }
  if n == 0 {
    return if reading { IOS_EOF } else { 0 };
  }
  let errno = crate::utils::errno();
  if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK { IOS_UNAVAILABLE }
  else if errno == libc::EINTR { IOS_INTERRUPTED }
  else { IOS_THROWN }
}

// Matches HotSpot's convertLongReturnVal in IOUtil.c exactly
fn convert_long_return_val(n: i64, reading: bool) -> i64 {
  if n > 0 { return n; }
  if n == 0 {
    return if reading { IOS_EOF as i64 } else { 0 };
  }
  let errno = crate::utils::errno();
  if errno == libc::EAGAIN || errno == libc::EWOULDBLOCK { IOS_UNAVAILABLE as i64 }
  else if errno == libc::EINTR { IOS_INTERRUPTED as i64 }
  else { IOS_THROWN as i64 }
}

/// Fold `data` into a running adler-32 value (zlib adler32.c). The packed value
/// holds s1 in the low 16 bits and s2 in the high 16 bits; both are reduced
/// mod BASE = 65521 (largest prime below 2^16).
fn adler32_update(adler: u32, data: &[u8]) -> u32 {
  const BASE: u32 = 65521;
  let mut s1 = adler & 0xFFFF;
  let mut s2 = (adler >> 16) & 0xFFFF;
  for &b in data {
    s1 = (s1 + b as u32) % BASE;
    s2 = (s2 + s1) % BASE;
  }
  (s2 << 16) | s1
}

fn crc32_table(crc: u32, byte: u8) -> u32 {
  const TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0u32;
    while i < 256 {
      let mut c = i;
      let mut j = 0;
      while j < 8 {
        if c & 1 != 0 {
          c = 0xEDB88320 ^ (c >> 1);
        } else {
          c >>= 1;
        }
        j += 1;
      }
      t[i as usize] = c;
      i += 1;
    }
    t
  };
  TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8)
}
