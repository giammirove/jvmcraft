//! The command line, as `java` reads it: the launcher's part (libjli/java.c) and that of
//! HotSpot (Arguments, JVMFlag). JVMCraft has the flags of a debug build.

use super::unified_logging as log;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const M: usize = 1024 * 1024;

/// How the class library's JDK, and its extracted classes, are found if JHOME and JMODS don't
/// say: in a folder above the program, where scripts/setup-jdk.sh puts them.
const JAVA_HOME: &str = "runtime/openjdk-25";
const MODULES: &str = "runtime/java_modules-25";

/// Why the VM isn't created: what to print.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Refusal { pub(crate) to_stdout: String, pub(crate) to_stderr: String }

pub(crate) const JVM_ERROR: &str = "Error: Could not create the Java Virtual Machine.\nError: A fatal exception has occurred. Program will exit.";

impl Refusal {
  /// JNI_EINVAL, with the message of the launcher.
  fn invalid(message: impl std::fmt::Display) -> Self {
    Refusal { to_stderr: format!("{message}\n{JVM_ERROR}"), ..Default::default() }
  }
  /// vm_exit_during_initialization
  fn initialization(message: &str) -> Self {
    Refusal { to_stdout: format!("Error occurred during initialization of VM\n{message}"), ..Default::default() }
  }
}

/// What a flag is set to, by its type in HotSpot.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FlagValue { Bool(bool), Int(i32), Intx(u32), Size(usize), Double(f64), Text(Option<String>), List(Vec<String>) }

impl FlagValue {
  fn kind(&self) -> &'static str {
    match self {
      FlagValue::Bool(_) => "bool",
      FlagValue::Int(_) => "int",
      FlagValue::Intx(_) => "intx",
      FlagValue::Size(_) => "size_t",
      FlagValue::Double(_) => "double",
      FlagValue::Text(_) => "ccstr",
      FlagValue::List(_) => "ccstrlist",
    }
  }
}

impl std::fmt::Display for FlagValue {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      FlagValue::Bool(value) => write!(f, "{value}"),
      FlagValue::Int(value) => write!(f, "{value}"),
      FlagValue::Intx(value) => write!(f, "{value}"),
      FlagValue::Size(value) => write!(f, "{value}"),
      FlagValue::Double(value) => write!(f, "{value:.6}"),
      FlagValue::Text(value) => f.write_str(value.as_deref().unwrap_or_default()),
      FlagValue::List(value) => f.write_str(&value.join("\n")),
    }
  }
}

/// A flag's type.
trait Value {
  const IS_BOOL: bool = false;
  fn get(&self) -> FlagValue;
  /// Err: what to say besides that it is wrong.
  fn set(&mut self, name: &str, text: &str) -> Result<(), String>;
}

impl Value for bool {
  const IS_BOOL: bool = true;
  fn get(&self) -> FlagValue { FlagValue::Bool(*self) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = match text { "+" => true, "-" => false, _ => return Err(String::new()) };
    Ok(())
  }
}

impl Value for u32 {
  fn get(&self) -> FlagValue { FlagValue::Intx(*self) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = parse_memory_size(text).and_then(|n| u32::try_from(n).ok()).ok_or_else(String::new)?;
    Ok(())
  }
}

impl Value for i32 {
  fn get(&self) -> FlagValue { FlagValue::Int(*self) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    let (is_negative, size) = text.strip_prefix('-').map_or((false, text), |size| (true, size));
    let value = parse_memory_size(size).and_then(|n| i32::try_from(n).ok()).ok_or_else(String::new)?;
    *self = if is_negative { -value } else { value };
    Ok(())
  }
}

impl Value for f64 {
  fn get(&self) -> FlagValue { FlagValue::Double(*self) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = text.parse().ok().filter(|n: &f64| n.is_finite()).ok_or_else(String::new)?;
    Ok(())
  }
}

/// ccstrlist: more than one adds to the list.
impl Value for Vec<String> {
  fn get(&self) -> FlagValue { FlagValue::List(self.clone()) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    self.push(text.to_owned());
    Ok(())
  }
}

/// A size in bytes
impl Value for usize {
  fn get(&self) -> FlagValue { FlagValue::Size(*self) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = parse_memory_size(text).ok_or_else(String::new)?;
    Ok(())
  }
}

/// The same; None: chosen by the VM.
impl Value for Option<usize> {
  fn get(&self) -> FlagValue { FlagValue::Size(self.unwrap_or_default()) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = Some(parse_memory_size(text).ok_or_else(String::new)?);
    Ok(())
  }
}

/// ccstr
impl Value for Option<String> {
  fn get(&self) -> FlagValue { FlagValue::Text(self.clone()) }
  fn set(&mut self, _: &str, text: &str) -> Result<(), String> {
    *self = Some(text.to_owned());
    Ok(())
  }
}

macro_rules! flags {
  ($($(#[doc = $doc:literal])* $name:ident: $type:ty = $default:expr $(, $low:literal ..= $high:expr)?;)*) => {
    #[allow(non_snake_case)] // HotSpot's names
    #[derive(Debug, Clone)]
    pub(crate) struct Flags { $($(#[doc = $doc])* #[cfg_attr(not(jit), allow(dead_code))] pub(crate) $name: $type,)* }

    impl Default for Flags {
      fn default() -> Self { Flags { $($name: $default,)* } }
    }

    impl Flags {
      /// Whether there is one of that name, and whether it is a bool.
      fn is_bool(name: &str) -> Option<bool> {
        match name { $(stringify!($name) => Some(<$type as Value>::IS_BOOL),)* _ => None }
      }

      pub(crate) const NAMES: &[&str] = &[$(stringify!($name),)*];

      /// JVMFlag::find_flag
      pub(crate) fn get(&self, name: &str) -> Option<FlagValue> {
        match name { $(stringify!($name) => Some(self.$name.get()),)* _ => None }
      }

      fn set(&mut self, name: &str, text: &str) -> Result<(), String> {
        match name {
          $(stringify!($name) => {
            self.$name.set(name, text)?;
            $(let (low, high): ($type, $type) = ($low, $high);
            if !(low..=high).contains(&self.$name) {
              let value = self.$name.get();
              return Err(format!("{} {name}={value} is outside the allowed range [ {} ... {} ]\n", value.kind(), low.get(), high.get()));
            })?
            Ok(())
          })*
          _ => unreachable!("{name} is no flag"),
        }
      }
    }
  };
}

flags! {
  /// -Xint turns it off.
  UseCompiler: bool = true;
  /// Compile while the interpreter goes on; -Xbatch turns it off.
  BackgroundCompilation: bool = true;
  /// C1 first. Without: C2 compiles what the interpreter found hot, and C1 only what C2 can't.
  TieredCompilation: bool = true;
  /// 0: the interpreter, 1 to 3: C1, 4: C2 too
  TieredStopAtLevel: u32 = 4, 0..=4;
  /// How often a method branches back in the interpreter before a loop is replaced by compiled code.
  Tier3BackEdgeThreshold: u32 = 60000;
  /// So many calls and jumps back together make a method hot.
  Tier3CompileThreshold: u32 = 2000;
  /// How many calls and jumps back make a method hot, relative to the usual; 0: as -Xint.
  CompileThresholdScaling: f64 = 1.0, 0.0..=1.7976931348623157e308;
  /// The memory for compiled code: 240 MB with both compilers, else 48 MB.
  ReservedCodeCacheSize: Option<usize> = None;
  Inline: bool = true;
  UseC1Optimizations: bool = true;
  /// Math.fma with the instruction for it. Without: as its Java code says, with BigDecimal.
  UseFMA: bool = true;
  /// A method that can't be compiled ends the VM.
  AbortVMOnCompilationFailure: bool = false;
  /// Of the commands there are `exclude`, `compileonly`, `dontinline`, `quiet`, and `memlimit` without a limit.
  CompileCommand: Vec<String> = vec![];
  /// Methods that run as they are, though the VM has its own code for them: see `vm_intrinsics`.
  DisableIntrinsic: Vec<String> = vec![];
  /// The same with a `-` before the name, or with a `+` that they don't.
  ControlIntrinsic: Vec<String> = vec![];
  /// Which objects compiled code has as constants. 2: all that it can, 1: only strings, classes, method handles
  /// and call sites.
  ScavengeRootsInCode: u32 = 2, 0..=2;
  /// Checks the MemberName in each call of a linkTo* method.
  VerifyMethodHandles: bool = false;
  CompileOnly: Vec<String> = vec![];
  /// At every nth call from compiled code to the VM, all frames of the thread go back to the
  /// interpreter.
  DeoptimizeALot: bool = false;
  DeoptimizeALotInterval: u32 = 5;
  TraceDeoptimization: bool = false;
  PrintCompilation: bool = false;
  /// Before register allocation and at the end.
  PrintInlining: bool = false;
  PrintEliminateAllocations: bool = false;
  PrintLIR: bool = false;
  /// As hex digits.
  PrintAssembly: bool = false;
  /// The names of compiled methods for `perf report`, in /tmp/perf-PID.map; as code is installed.
  DumpPerfMapAtExit: bool = false;

  /// -Xmx
  MaxHeapSize: Option<usize> = None;
  /// -Xms
  InitialHeapSize: Option<usize> = None;
  /// The memory that the sizes of the heap are chosen by, and how much of it they get.
  MaxRAM: Option<usize> = None;
  MaxRAMPercentage: f64 = 25.0, 0.0..=100.0;
  /// The maximum where there is little memory.
  MinRAMPercentage: f64 = 50.0, 0.0..=100.0;
  InitialRAMPercentage: f64 = 1.5625, 0.0..=100.0;
  /// The size of the young generation at first and at most; -Xmn sets both.
  NewSize: Option<usize> = None;
  MaxNewSize: Option<usize> = None;
  /// After so many young collections an object goes to the old generation, or before.
  MaxTenuringThreshold: u32 = 15, 0..=16;
  /// So many milliseconds a soft reference stays unused, for each MB that is free.
  SoftRefLRUPolicyMSPerMB: u32 = 1000;
  /// System.gc() does nothing.
  DisableExplicitGC: bool = false;
  /// For concurrent collectors: there is none.
  ExplicitGCInvokesConcurrent: bool = false;
  /// For the parallel collector.
  UseGCOverheadLimit: bool = true;
  /// -Xnoclassgc turns it off. Classes aren't unloaded yet.
  ClassUnloading: bool = true;
  /// The most that classes can have, with all that belongs to them.
  MaxMetaspaceSize: Option<usize> = None;
  /// The most that the classes themselves can have (`class_space`).
  CompressedClassSpaceSize: usize = crate::class_loader::class_space::DEFAULT_SIZE, 1048576..=crate::class_loader::class_space::MAX_FLAG;
  /// The most that direct buffers can have.
  MaxDirectMemorySize: Option<usize> = None;
  /// So many CPUs there are for the VM and the program; -1: as many as it finds.
  ActiveProcessorCount: i32 = -1;
  /// A young collection at every safepoint poll.
  ScavengeALot: bool = false;
  /// A full one.
  FullGCALot: bool = false;
  /// Not in HotSpot: only at polls and allocations of compiled code.
  ScavengeCompiledALot: bool = false;
  /// Not in HotSpot: only where a thread could have to wait, and so find a collection done
  /// (`JavaThread::may_collect`). Cheap enough for the whole test suite.
  ScavengeWaitsALot: bool = false;
  /// As -Xlog:gc and -Xlog:gc*.
  PrintGC: bool = false;
  PrintGCDetails: bool = false;
  /// Check the remembered set before each collection, and the heap after it.
  VerifyBeforeGC: bool = false;
  VerifyAfterGC: bool = false;
  /// Overwrite memory that a collection freed, so that a stale reference crashes.
  ZapUnusedHeapArea: bool = false;

  /// What the stack of a thread must have left for the VM and native code when compiled code calls
  /// a method, in pages of 4 KB.
  StackShadowPages: u32 = 20, 10..=50;
  /// -Xss, in KB; 0: what the system has for the first thread.
  ThreadStackSize: u32 = 1024, 0..=1048576;
  /// -Xrs: signals do what they do in any program, instead of running shutdown hooks.
  ReduceSignalUsage: bool = false;
  /// When the class library gets the arguments of a bootstrap method itself. 0: never, 1: if the
  /// method takes a BootstrapCallInfo or arguments depend on each other, 2: if not all are resolved, 3: always.
  UseBootstrapCallInfo: u32 = 1, 0..=3;
  /// Strings of Latin-1 characters have one byte for each.
  CompactStrings: bool = true;
  /// There are none.
  UseBASE64Intrinsics: bool = false;

  /// Each thread allocates in a part of eden of its own. Without: each object is allocated under a lock.
  UseTLAB: bool = true;
  /// The heap has pages of the usual size only.
  UseLargePages: bool = false;
  /// The only collector there is; it works as Serial does.
  UseSerialGC: bool = true;
  /// The limits of the container are those of the computer. Only on Linux.
  UseContainerSupport: bool = true;
  /// How monitors work inside: 2 is the lightweight locking that there is. It makes no difference for programs.
  LockingMode: i32 = 2, 0..=2;
  /// Stack traces have the frames of method handles, too.
  ShowHiddenFrames: bool = false;
  /// GetIntField and so on have only one version.
  UseFastJNIAccessors: bool = true;
  /// Virtual threads that give their carrier back: there are none, so each has a thread of its own.
  VMContinuations: bool = false;
  /// The natives of jdk.test.whitebox.WhiteBox, for tests of the VM.
  WhiteBoxAPI: bool = false;

  /// All flags with their values, before the program starts.
  PrintFlagsFinal: bool = false;
  /// Where that goes: to stdout, to `LogFile`, or both.
  DisplayVMOutput: bool = true;
  DisplayVMOutputToStderr: bool = false;
  LogVMOutput: bool = false;
  LogFile: Option<String> = None;

  /// The most frames of a stack trace; 0: all.
  MaxJavaStackTraceDepth: u32 = 1024, 0..=1073741823;
  /// What a NullPointerException says about the code.
  ShowCodeDetailsInExceptionMessages: bool = true;

  /// Commands for the first java.lang.OutOfMemoryError that the VM throws.
  OnOutOfMemoryError: Vec<String> = vec![];
  /// The VM ends at the first one.
  ExitOnOutOfMemoryError: bool = false;

  UnlockDiagnosticVMOptions: bool = true;
  UnlockExperimentalVMOptions: bool = false;
  IgnoreUnrecognizedVMOptions: bool = false;
}

impl Flags {
  /// Metaspace::ergo_initialize
  fn limit_metaspace(&mut self) {
    use crate::class_loader::class_space::{DEFAULT_SIZE, MAX_SIZE, RESERVE_ALIGNMENT};
    /// Metaspace::commit_alignment
    const COMMIT_ALIGNMENT: usize = 64 << 10;
    self.MaxMetaspaceSize = self.MaxMetaspaceSize.map(|max| max.max(COMMIT_ALIGNMENT));
    let given = self.CompressedClassSpaceSize;
    // At most 80 % of the metaspace.
    let max = self.MaxMetaspaceSize.map_or(MAX_SIZE, |max| MAX_SIZE.min(8 * (max / 10)));
    let size = given.min(max).next_multiple_of(RESERVE_ALIGNMENT).max(RESERVE_ALIGNMENT);
    if given != DEFAULT_SIZE && size != given {
      log::log(log::Level::Warning, log::METASPACE, &format!("CompressedClassSpaceSize adjusted from user input {given} bytes to {size} bytes"));
    }
    self.CompressedClassSpaceSize = size;
  }
}

/// Arguments::Mode
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Mode { Interpreted, Mixed, Compiled }

#[derive(Debug, Clone)]
pub(crate) struct Arguments {
  pub(crate) flags: Flags,
  pub(crate) mode: Mode,
  pub(crate) class_path: String,
  /// -D, and what other options become, in this order.
  pub(crate) properties: Vec<(String, String)>,
  /// The flags among the options.
  given: Vec<String>,
  /// All, but for those that the launcher makes for the class path and the program.
  options: Vec<String>,
  /// -Xbootclasspath/a
  pub(crate) boot_class_path_append: String,
  /// --patch-module: modules, and where their classes are looked for first.
  patches: Vec<(String, String)>,
  pub(crate) assertions: super::java_assertions::JavaAssertions,
  pub(crate) enable_preview: bool,
  /// --finalization
  pub(crate) finalization: bool,
  /// -verbose:gc or -Xloggc:FILE, whichever is last
  verbose_gc: Option<VerboseGc>,
}

#[derive(Debug, Clone)]
enum VerboseGc { Stdout, File(String) }

impl Default for Arguments {
  fn default() -> Self {
    Arguments {
      flags: Flags::default(), mode: Mode::Mixed, class_path: String::new(), properties: vec![],
      given: vec![], options: vec![], boot_class_path_append: String::new(), patches: vec![], assertions: Default::default(),
      enable_preview: false, finalization: true,
      verbose_gc: None,
    }
  }
}

static ARGUMENTS: OnceLock<Arguments> = OnceLock::new();

/// Those of this process.
#[cfg(not(test))]
pub(crate) fn arguments() -> &'static Arguments { ARGUMENTS.get().expect("the command line is read first") }

/// The tests of the VM's internals have no command line: VM_OPTIONS has the options.
#[cfg(test)]
pub(crate) fn arguments() -> &'static Arguments {
  ARGUMENTS.get_or_init(|| {
    let mut arguments = Arguments::default();
    arguments.add_from("VM_OPTIONS").unwrap();
    arguments
  })
}

pub(crate) fn flags() -> &'static Flags { &arguments().flags }

/// !FLAG_IS_DEFAULT
pub(crate) fn is_given(flag: &str) -> bool { arguments().given.iter().any(|name| name == flag) }

/// The flags as they are used: with what the VM chose itself.
pub(crate) fn final_flags() -> Flags {
  let max = super::gc::gc_threshold();
  Flags { MaxHeapSize: Some(max), InitialHeapSize: Some(super::gc::initial_heap_size(max)), MaxRAM: Some(super::gc::ergo_phys_mem()), ..flags().clone() }
}

/// defaultStream::write
pub(crate) fn print_to_tty(text: &str) {
  let flags = flags();
  if flags.DisplayVMOutput { if flags.DisplayVMOutputToStderr { eprint!("{text}") } else { print!("{text}") } }
}

/// JVMFlag::printFlags for -XX:+PrintFlagsFinal
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn print_final_flags() -> std::io::Result<()> {
  let flags = final_flags();
  if !flags.PrintFlagsFinal { return Ok(()); }
  let mut names = Flags::NAMES.to_vec();
  names.sort_unstable();
  let lines: String = names.into_iter().map(|name| describe_flag(name, &flags.get(name).expect("it is a flag"), is_given(name))).collect();
  let text = format!("[Global flags]\n{lines}");
  print_to_tty(&text);
  if !flags.LogVMOutput { return Ok(()); }
  // defaultStream::init_log
  let process = std::process::id();
  let file = flags.LogFile.unwrap_or_else(|| "hotspot_%p.log".to_owned()).replace("%p", &format!("pid{process}"));
  std::fs::write(file, format!("<?xml version='1.0' encoding='UTF-8'?>\n<hotspot_log version='160 1' process='{process}'>\n<tty>\n{text}</tty>\n</hotspot_log>\n"))
}

/// JVMFlag::print_on
fn describe_flag(name: &str, value: &FlagValue, is_given: bool) -> String {
  let (kind, value) = (value.kind(), value.to_string().replace('\n', &format!("\n          {name:<39} += ")));
  let origin = if is_given { "command line" } else { "default" };
  format!("{kind:>9} {name:<39}  = {value:<30} {:>20} {{{origin}}}\n", "{product}")
}

#[cfg_attr(test, allow(dead_code))]
pub(crate) fn publish(arguments: Arguments) { ARGUMENTS.set(arguments).expect("the command line is read once"); }

impl Arguments {
  /// The options of the VM, and the variables that add to them.
  pub(crate) fn parse(options: Vec<String>) -> Result<Arguments, Refusal> {
    let mut arguments = Arguments::default();
    // It counts for the options before it, too.
    let ignore = "-XX:+IgnoreUnrecognizedVMOptions";
    arguments.flags.IgnoreUnrecognizedVMOptions = options.iter().any(|a| a == ignore);
    arguments.add_from("JAVA_TOOL_OPTIONS")?;
    for option in &options { arguments.add(option)?; }
    arguments.add_from("_JAVA_OPTIONS")?;
    // CompilerConfig::is_interpreter_only
    if arguments.flags.CompileThresholdScaling == 0.0 { arguments.set_mode(Mode::Interpreted); }
    if let (Some(initial), Some(max)) = (arguments.flags.InitialHeapSize, arguments.flags.MaxHeapSize) {
      if initial > max { return Err(Refusal::initialization("Initial heap size set to a larger value than the maximum heap size")); }
    }
    if !arguments.enable_gc_logging() { return Err(Refusal::invalid("")); }
    super::vm_intrinsics::check(&arguments.flags).map_err(Refusal::invalid)?;
    if arguments.flags.ScavengeRootsInCode == 0 {
      warning("Forcing ScavengeRootsInCode non-zero");
      arguments.flags.ScavengeRootsInCode = 1;
    }
    arguments.flags.limit_metaspace();
    // os::large_page_init
    if arguments.flags.UseLargePages {
      log::log(log::Level::Warning, log::PAGESIZE, "UseLargePages disabled, no large pages configured and available on the system.");
      arguments.flags.UseLargePages = false;
    }
    Ok(arguments)
  }

  /// Arguments::parse_options_environment_variable
  fn add_from(&mut self, variable: &str) -> Result<(), Refusal> {
    let Ok(options) = std::env::var(variable) else { return Ok(()) };
    if !cfg!(test) { eprintln!("Picked up {variable}: {options}"); }
    split_options(&options).ok_or_else(|| Refusal::invalid(format!("Unmatched quote in {variable}")))?
      .iter().try_for_each(|option| self.add(option))
  }

  /// Arguments::handle_deprecated_print_gc_flags
  fn enable_gc_logging(&self) -> bool {
    let (gc, details) = (self.flags.PrintGC, self.flags.PrintGCDetails);
    if gc { log::log(log::Level::Warning, log::GC, "-XX:+PrintGC is deprecated. Will use -Xlog:gc instead."); }
    if details { log::log(log::Level::Warning, log::GC, "-XX:+PrintGCDetails is deprecated. Will use -Xlog:gc* instead."); }
    match &self.verbose_gc {
      Some(VerboseGc::File(file)) => log::enable_gc_logging(Some(file), details),
      None if !gc && !details => true,
      _ => log::enable_gc_logging(None, details),
    }
  }

  /// Arguments::jvm_args_array
  pub(crate) fn options(&self) -> &[String] { &self.options }

  /// Arguments::parse_xss, in KB
  fn thread_stack_size(option: &str, size: &str) -> Result<u32, Refusal> {
    let refuse = |why: &str| Refusal::invalid(format!("Invalid thread stack size: {option}{why}"));
    let size = parse_memory_size(size).ok_or_else(|| refuse(""))?;
    if size > 1 << 30 { return Err(refuse("\nThe specified size exceeds the maximum representable size.")); }
    Ok(size.div_ceil(1024) as u32)
  }

  /// Arguments::parse_each_vm_init_arg
  fn add(&mut self, option: &str) -> Result<(), Refusal> {
    if !option.starts_with("-Djava.class.path") && !option.starts_with("-Dsun.java.command") { self.options.push(option.to_owned()); }
    if let Some(flag) = option.strip_prefix("-XX:") { return self.set_flag(flag); }
    if let Some(define) = option.strip_prefix("-D").filter(|d| !d.is_empty()) {
      let (name, value) = define.split_once('=').unwrap_or((define, ""));
      if name == "java.class.path" { self.class_path = value.to_owned(); }
      let unsupported = |why: &str| Err(Refusal { to_stdout: format!("{option} is not supported. {why}"), to_stderr: JVM_ERROR.to_owned() });
      match name {
        "java.endorsed.dirs" if !matches!(value, "" | "\"\"") => return unsupported("Endorsed standards and standalone APIs\n\
          in modular form will be supported via the concept of upgradeable modules."),
        "java.ext.dirs" if !matches!(value, "" | "\"\"") => return unsupported(" Use -classpath instead."),
        _ => {}
      }
      // Arguments::is_internal_module_property
      if let Some(rest) = name.strip_prefix("jdk.module.") {
        let is_internal = |property: &str| rest.strip_prefix(property).is_some_and(|after| after.is_empty() || after.starts_with('.'));
        if ["addexports", "addreads", "addopens", "patch", "addmods", "limitmods", "path", "upgrade.path", "enable.native.access"].into_iter().any(is_internal) {
          warning("Ignoring system property options whose names match the '-Djdk.module.*'. names that are reserved for internal use.");
          return Ok(());
        }
      }
      self.properties.push((name.to_owned(), value.to_owned()));
      return Ok(());
    }
    // What ModuleBootstrap reads as numbered properties.
    for (prefix, name) in [("--add-modules=", "addmods"), ("--add-reads=", "addreads"), ("--add-exports=", "addexports"), ("--add-opens=", "addopens"),
                           ("--enable-native-access=", "enable.native.access")] {
      if let Some(value) = option.strip_prefix(prefix) { self.add_module_property(name, value); return Ok(()); }
    }
    // The last one counts.
    for (prefix, name) in [("--limit-modules=", "limitmods"), ("--module-path=", "path"), ("--upgrade-module-path=", "upgrade.path"), ("--illegal-native-access=", "illegal.native.access")] {
      if let Some(value) = option.strip_prefix(prefix) {
        self.properties.push((format!("jdk.module.{name}"), value.to_owned()));
        return Ok(());
      }
    }
    if let Some(value) = option.strip_prefix("--patch-module=") { return self.add_patch(value); }
    let heap_size = |text: &str, which: &str| parse_memory_size(text).filter(|&n| n > 0)
      .ok_or_else(|| Refusal::invalid(format!("Invalid {which} heap size: {option}")));
    match option {
      "-Xint" => self.set_mode(Mode::Interpreted),
      "-Xmixed" => self.set_mode(Mode::Mixed),
      "-Xcomp" => self.set_mode(Mode::Compiled),
      "-Xrs" => self.flags.ReduceSignalUsage = true,
      "-Xnoclassgc" => self.flags.ClassUnloading = false,
      // There is no archive of classes.
      "-Xshare:off" | "-Xshare:auto" => {}
      // As a HotSpot without INCLUDE_JNI_CHECK.
      "-Xcheck:jni" => warning("JNI CHECKING is not supported in this VM"),
      "-Xdebug" => warning("Option -Xdebug was deprecated in JDK 22 and will likely be removed in a future release."),
      "--enable-preview" => self.enable_preview = true,
      "--finalization=enabled" => self.finalization = true,
      "--finalization=disabled" => self.finalization = false,
      "-Xbatch" => self.flags.BackgroundCompilation = false,
      "-verbose:gc" => if self.verbose_gc.is_none() { self.verbose_gc = Some(VerboseGc::Stdout); },
      "-verbose" => { log::set_verbose("class"); }
      "-Xlog:help" => { log::print_help(); std::process::exit(0) }
      "-Xlog:disable" => log::disable(),
      "-ea" | "-enableassertions" => self.assertions.user_default = true,
      "-da" | "-disableassertions" => self.assertions.user_default = false,
      "-esa" | "-enablesystemassertions" => self.assertions.system_default = true,
      "-dsa" | "-disablesystemassertions" => self.assertions.system_default = false,
      _ => if let Some(size) = option.strip_prefix("-Xmx") {
        self.set_max_heap(heap_size(size, "maximum")?)?;
      } else if let Some(size) = option.strip_prefix("-Xms") {
        self.flags.InitialHeapSize = Some(heap_size(size, "initial")?);
      } else if let Some(size) = option.strip_prefix("-Xmn") {
        let size = parse_memory_size(size).filter(|&n| n > 0)
          .ok_or_else(|| Refusal::invalid(format!("Invalid initial young generation size: {option}")))?;
        (self.flags.NewSize, self.flags.MaxNewSize) = (Some(size), Some(size));
        self.given.extend(["NewSize", "MaxNewSize"].map(str::to_owned));
      } else if let Some(size) = option.strip_prefix("-Xss") {
        self.flags.ThreadStackSize = Self::thread_stack_size(option, size)?;
        self.given.push("ThreadStackSize".to_owned());
      } else if let Some(value) = option.strip_prefix("--finalization=") {
        return Err(Refusal::invalid(format!("Invalid finalization value '{value}', must be 'disabled' or 'enabled'.")));
      } else if let Some(value) = option.strip_prefix("--sun-misc-unsafe-memory-access=") {
        if !matches!(value, "allow" | "warn" | "debug" | "deny") {
          return Err(Refusal::invalid(format!("Value specified to --sun-misc-unsafe-memory-access not recognized: '{value}'")));
        }
        self.properties.push(("sun.misc.unsafe.memory.access".to_owned(), value.to_owned()));
      } else if option.starts_with("--illegal-access=") {
        warning(&format!("Ignoring option {option}; support was removed in 17.0"));
      } else if let Some(path) = option.strip_prefix("-Xbootclasspath/a:") {
        // Arguments::append_sysclasspath
        if !self.boot_class_path_append.is_empty() { self.boot_class_path_append.push(':'); }
        self.boot_class_path_append.push_str(path);
      } else if let Some(name) = option.strip_prefix("-ea:").or_else(|| option.strip_prefix("-enableassertions:")) {
        self.assertions.add_option(name, true);
      } else if let Some(name) = option.strip_prefix("-da:").or_else(|| option.strip_prefix("-disableassertions:")) {
        self.assertions.add_option(name, false);
      } else if let Some(what) = option.strip_prefix("-verbose:") {
        // What there isn't is ignored.
        log::set_verbose(what);
      } else if let Some(file) = option.strip_prefix("-Xloggc:") {
        log::log(log::Level::Warning, log::GC, &format!("-Xloggc is deprecated. Will use -Xlog:gc:{file} instead."));
        self.verbose_gc = Some(VerboseGc::File(file.to_owned()));
      } else if let Some(what) = option.strip_prefix("-Xlog") {
        let is_valid = if what.is_empty() { log::parse_command_line("") } else { what.strip_prefix(':').is_some_and(log::parse_command_line) };
        if !is_valid { return Err(Refusal::invalid(format!("Invalid -Xlog option '{option}', see error log for details."))); }
      } else if !(self.flags.IgnoreUnrecognizedVMOptions && (option.starts_with("-X") || option.starts_with("-verbose"))) {
        return Err(Refusal::invalid(format!("Unrecognized option: {option}")));
      },
    }
    Ok(())
  }

  /// jdk.module.NAME.N; also for those of a jar's manifest.
  pub(crate) fn add_module_property(&mut self, name: &str, value: &str) {
    let prefix = format!("jdk.module.{name}.");
    let count = self.properties.iter().filter(|(k, _)| k.starts_with(&prefix)).count();
    self.properties.push((format!("{prefix}{count}"), value.to_owned()));
  }

  /// Arguments::process_patch_mod_option
  fn add_patch(&mut self, value: &str) -> Result<(), Refusal> {
    let Some((module, path)) = value.split_once('=') else {
      return Err(Refusal { to_stdout: "Missing '=' in --patch-module specification".into(), to_stderr: JVM_ERROR.into() });
    };
    if module == "java.base" && self.patches.iter().any(|(m, _)| m == module) {
      return Err(Refusal::initialization("Cannot specify java.base more than once to --patch-module"));
    }
    self.patches.push((module.to_owned(), path.to_owned()));
    self.add_module_property("patch", value);
    Ok(())
  }

  /// ClassLoader::_patch_mod_entries: where the classes of `module` are looked for first.
  pub(crate) fn patches_of<'a>(&'a self, module: &'a str) -> impl Iterator<Item = &'a str> {
    self.patches.iter().filter(move |(m, _)| m == module).flat_map(|(_, path)| path.split(':')).filter(|p| !p.is_empty())
  }

  fn set_mode(&mut self, mode: Mode) {
    self.mode = mode;
    self.flags.UseCompiler = mode != Mode::Interpreted;
    self.flags.BackgroundCompilation = mode != Mode::Compiled;
  }

  fn set_max_heap(&mut self, size: usize) -> Result<(), Refusal> {
    if size < 2 * M { return Err(Refusal::initialization("Too small maximum heap")); }
    self.flags.MaxHeapSize = Some(size);
    Ok(())
  }

  /// -XX:ReservedCodeCacheSize, with the checks of CompilerConfig::check_args_consistency
  fn set_code_cache_size(&mut self, size: &str, flag: &str) -> Result<(), Refusal> {
    const INITIAL_SIZE: usize = 2496 << 10;
    const LIMIT: usize = 2 << 30;
    let size = parse_memory_size(size).filter(|&n| n > 0)
      .ok_or_else(|| Refusal::invalid(format!("Invalid maximum code cache size: -XX:{flag}.")))?;
    if size < INITIAL_SIZE {
      return Err(Refusal::invalid(format!("Invalid ReservedCodeCacheSize: {}K. Must be at least InitialCodeCacheSize={}K.", size >> 10, INITIAL_SIZE >> 10)));
    }
    if size > LIMIT {
      return Err(Refusal::invalid(format!("Invalid ReservedCodeCacheSize={}M. Must be at most {}M.", size >> 20, LIMIT >> 20)));
    }
    self.flags.ReservedCodeCacheSize = Some(size);
    Ok(())
  }

  /// Arguments::process_argument
  fn set_flag(&mut self, text: &str) -> Result<(), Refusal> {
    let sign = text.chars().next().filter(|c| matches!(c, '+' | '-'));
    let argument = if sign.is_some() { &text[1..] } else { text };
    let (name, value) = argument.split_once('=').map_or((argument, None), |(name, value)| (name, Some(value)));
    // GCConfig::fail_if_non_included_gc_is_selected
    if sign == Some('+') && matches!(name, "UseG1GC" | "UseParallelGC" | "UseZGC" | "UseShenandoahGC" | "UseEpsilonGC") {
      return Err(Refusal::initialization(&format!("Option -XX:+{name} not supported")));
    }
    let Some(is_bool) = Flags::is_bool(name) else {
      if self.flags.IgnoreUnrecognizedVMOptions { return Ok(()); }
      return Err(Refusal::invalid(format!("Unrecognized VM option '{argument}'")));
    };
    self.given.push(name.to_owned());
    // Arguments::handle_aliases_and_deprecation
    if name == "LockingMode" { warning("Option LockingMode was deprecated in version 24.0 and will likely be removed in a future release."); }
    let improper = |why: String| Refusal::invalid(format!("{why}Improperly specified VM option '{argument}'"));
    match (is_bool, sign, value) {
      (true, None, _) => Err(Refusal::invalid(format!("Missing +/- setting for VM option '{argument}'"))),
      (false, Some(_), _) => Err(Refusal::invalid(format!("Unexpected +/- setting in VM option '{argument}'"))),
      (true, Some(sign), None) => self.flags.set(name, sign.encode_utf8(&mut [0; 4])).map_err(improper),
      (false, None, Some(size)) if name == "MaxHeapSize" => {
        let size = parse_memory_size(size).ok_or_else(|| Refusal::invalid(format!("Invalid maximum heap size: -XX:{argument}")))?;
        self.set_max_heap(size)
      }
      (false, None, Some(size)) if name == "ReservedCodeCacheSize" => self.set_code_cache_size(size, text),
      (false, None, Some(value)) => {
        self.flags.set(name, value).map_err(improper)?;
        self.check_methods(name, value)
      }
      _ => Err(improper(String::new())),
    }
  }

  /// CompilerOracle::parse_from_line, for what it can't read.
  fn check_methods(&self, name: &str, value: &str) -> Result<(), Refusal> {
    let why = match name {
      "CompileCommand" => match value.split([',', ' ']).next() {
        Some("exclude" | "compileonly" | "dontinline" | "quiet") => return Ok(()),
        // The memory of a compilation isn't counted, so there can't be a limit.
        Some("memlimit") if value.ends_with(",0") => return Ok(()),
        command => format!("Unrecognized option '{}'", command.unwrap_or_default()),
      },
      _ => return Ok(()),
    };
    Err(Refusal {
      to_stdout: format!("{name}: An error occurred during parsing\nError: {why}\nLine: '{value}'"), to_stderr: JVM_ERROR.to_owned(),
    })
  }

  /// java.vm.info (Abstract_VM_Version::vm_info_string)
  pub(crate) fn vm_info(&self) -> &'static str {
    match self.mode {
      Mode::Interpreted => "interpreted mode",
      Mode::Mixed => "mixed mode",
      Mode::Compiled => "compiled mode",
    }
  }
}

pub(crate) fn warning(message: &str) { eprintln!("OpenJDK 64-Bit Server VM warning: {message}"); }

/// parse_integer: decimal or hexadecimal, with a unit.
pub(crate) fn parse_memory_size(text: &str) -> Option<usize> {
  let (digits, shift) = match text.as_bytes().last()? {
    b'k' | b'K' => (&text[..text.len() - 1], 10),
    b'm' | b'M' => (&text[..text.len() - 1], 20),
    b'g' | b'G' => (&text[..text.len() - 1], 30),
    b't' | b'T' => (&text[..text.len() - 1], 40),
    _ => (text, 0),
  };
  let number = match digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
    Some(hex) => usize::from_str_radix(hex, 16),
    None if digits.starts_with('+') => return None,
    None => digits.parse(),
  };
  number.ok()?.checked_mul(1 << shift)
}

/// Arguments::parse_options_buffer: words, of which parts can be in quotes.
pub(crate) fn split_options(text: &str) -> Option<Vec<String>> {
  let mut options = vec![];
  let mut word: Option<String> = None;
  let mut quote = None;
  for c in text.chars() {
    match quote {
      Some(q) if c == q => quote = None,
      Some(_) => word.get_or_insert_default().push(c),
      None if c == '"' || c == '\'' => { quote = Some(c); word.get_or_insert_default(); }
      None if c.is_ascii_whitespace() => options.extend(word.take()),
      None => word.get_or_insert_default().push(c),
    }
  }
  options.extend(word);
  quote.is_none().then_some(options)
}

/// JLI_WildcardExpandClasspath: `DIR/*` are the jars in it.
pub(crate) fn expand_wildcards(class_path: &str) -> String {
  let expand = |entry: &str| -> Option<Vec<String>> {
    let directory = entry.strip_suffix('*').filter(|d| d.is_empty() || d.ends_with('/'))?;
    let files = std::fs::read_dir(if directory.is_empty() { "." } else { directory }).ok()?;
    let mut jars: Vec<_> = files.flatten().filter_map(|file| file.file_name().into_string().ok())
      .filter(|name| name.ends_with(".jar") || name.ends_with(".JAR")).map(|name| format!("{directory}{name}")).collect();
    jars.sort();
    (!jars.is_empty()).then_some(jars)
  };
  class_path.split(':').flat_map(|entry| expand(entry).unwrap_or_else(|| vec![entry.to_owned()])).collect::<Vec<_>>().join(":")
}

fn program() -> PathBuf { std::env::current_exe().and_then(std::fs::canonicalize).unwrap_or_default() }

fn find(variable: &str, folder: &str) -> PathBuf {
  if let Some(path) = std::env::var_os(variable) { return path.into(); }
  program().ancestors().map(|above| above.join(folder)).find(|path| path.is_dir()).unwrap_or_default()
}

/// java.home (os::jvm_path)
pub(crate) fn java_home() -> &'static str {
  static HOME: OnceLock<String> = OnceLock::new();
  HOME.get_or_init(|| {
    // The program may be the bin/java of a JDK.
    let own = program().ancestors().nth(2).filter(|home| home.join("lib/modules").is_file()).map(PathBuf::from);
    let folder = own.filter(|_| std::env::var_os("JHOME").is_none()).unwrap_or_else(|| find("JHOME", JAVA_HOME));
    // For macOS the JDK comes in a bundle.
    let bundled = std::fs::read_dir(&folder).into_iter().flatten().flatten()
      .map(|entry| entry.path().join("Contents/Home")).find(|home| home.is_dir());
    let home = bundled.unwrap_or(folder);
    // Without links: the class library resolves the paths of its files too.
    std::fs::canonicalize(&home).unwrap_or(home).to_string_lossy().into_owned()
  })
}

/// Where the extracted modules are.
pub(crate) fn modules() -> &'static str {
  static HOME: OnceLock<String> = OnceLock::new();
  HOME.get_or_init(|| find("JMODS", MODULES).to_string_lossy().into_owned())
}

/// JVM_CLASSFILE_MAJOR_VERSION of the class library.
pub(crate) fn classfile_major_version() -> u16 {
  static VERSION: OnceLock<u16> = OnceLock::new();
  *VERSION.get_or_init(|| crate::native::native_impl::classfile_major_version_of(java_home()))
}

/// Whether the class library is there.
pub(crate) fn check_jdk() -> Result<(), Refusal> {
  let missing = if !Path::new(java_home()).join("lib/modules").is_file() { format!("JHOME, the JDK ({JAVA_HOME})") }
    else if !Path::new(modules()).join("java.base").is_dir() { format!("JMODS, its extracted classes ({MODULES})") }
    else { return Ok(()) };
  Err(Refusal { to_stderr: format!("Error: Could not find {missing}: scripts/setup-jdk.sh makes it"), ..Default::default() })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parse(line: &str) -> Result<Arguments, Refusal> { Arguments::parse(split_options(line).unwrap()) }

  fn refusal(line: &str) -> String { { let r = parse(line).unwrap_err(); format!("{}{}", r.to_stdout, r.to_stderr) }.lines().next().unwrap().to_owned() }

  #[test]
  fn flags_are_set() {
    let flags = parse("-Xbatch -XX:TieredStopAtLevel=1 -XX:-Inline -XX:CompileOnly=A.b,C.d -XX:InitialHeapSize=0x10k").unwrap().flags;
    assert!(!flags.BackgroundCompilation && !flags.Inline);
    assert_eq!((flags.TieredStopAtLevel, flags.InitialHeapSize), (1, Some(16 << 10)));
    assert_eq!(flags.CompileOnly, ["A.b,C.d"]);
  }

  #[test]
  fn modules_are_numbered() {
    let arguments = parse("--add-opens=a/b=c --add-opens=d/e=f").unwrap();
    assert_eq!(arguments.properties, [("jdk.module.addopens.0".into(), "a/b=c".into()), ("jdk.module.addopens.1".into(), "d/e=f".into())]);
  }

  #[test]
  fn modules_are_patched() {
    let arguments = parse("--patch-module=java.base=a:b --patch-module=c=d").unwrap();
    assert_eq!(arguments.properties, [("jdk.module.patch.0".into(), "java.base=a:b".into()), ("jdk.module.patch.1".into(), "c=d".into())]);
    assert_eq!(arguments.patches_of("java.base").collect::<Vec<_>>(), ["a", "b"]);
  }

  /// What java prints first.
  #[test]
  fn wrong_options_are_refused() {
    assert_eq!(refusal("-Xfoo"), "Unrecognized option: -Xfoo");
    assert_eq!(refusal("-XX:+Foo"), "Unrecognized VM option 'Foo'");
    assert_eq!(refusal("-XX:Inline=3"), "Missing +/- setting for VM option 'Inline=3'");
    assert_eq!(refusal("-XX:-Inline=3"), "Improperly specified VM option 'Inline=3'");
    assert_eq!(refusal("-XX:+MaxHeapSize"), "Unexpected +/- setting in VM option 'MaxHeapSize'");
    assert_eq!(refusal("-XX:MaxRAMPercentage=101"), "double MaxRAMPercentage=101.000000 is outside the allowed range [ 0.000000 ... 100.000000 ]");
    assert_eq!(refusal("-XX:MaxRAMPercentage=12x"), "Improperly specified VM option 'MaxRAMPercentage=12x'");
    assert_eq!(refusal("-XX:TieredStopAtLevel=9"), "intx TieredStopAtLevel=9 is outside the allowed range [ 0 ... 4 ]");
    assert_eq!(refusal("-Xmxfoo"), "Invalid maximum heap size: -Xmxfoo");
    assert_eq!(refusal("-Xms4g -Xmx1g"), "Error occurred during initialization of VM");
    assert!(parse("-XX:+IgnoreUnrecognizedVMOptions -XX:+Foo").is_ok());
  }
}

#[test]
fn metaspace_limits() {
  const M: usize = 1 << 20;
  let class_space = |max: Option<usize>, class_space: usize| {
    let mut flags = Flags { MaxMetaspaceSize: max, CompressedClassSpaceSize: class_space, ..Flags::default() };
    flags.limit_metaspace();
    flags.CompressedClassSpaceSize / M
  };
  // As HotSpot has them.
  assert_eq!(class_space(None, 1024 * M), 1024);
  assert_eq!(class_space(None, 20 * M), 32);
  assert_eq!(class_space(Some(32 * M), 1024 * M), 32);
  assert_eq!(class_space(Some(16 * M), 4 * M), 16);
}
