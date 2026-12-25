//! `java`'s command line and what it runs (libjli: java.c and args.c). The options that aren't the
//! launcher's go to the VM.

use color_eyre::eyre::Result;

use crate::runtime::arguments::{expand_wildcards, java_home, split_options, Refusal};
use crate::native::native_impl::jdk_runtime_version;
use crate::class_loader::zip::ZipArchive;
use crate::runtime::jvm::{vm, vm_mut, RegisteredThread, JVM};
use crate::runtime::thread::ExitType;
use crate::runtime::types::Slot;

/// LaunchMode, with the numbers that LauncherHelper has.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Mode {
  #[default]
  Unknown = 0,
  Class,
  Jar,
  Module,
  Source,
}

/// What to do once the VM runs.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Launch {
  pub(crate) mode: Mode,
  /// The class, jar or module.
  pub(crate) what: Option<String>,
  pub(crate) arguments: Vec<String>,
  show_settings: Option<String>,
  show_resolved_modules: bool,
  list_modules: bool,
  validate_modules: bool,
  describe_module: Option<String>,
  print_version: bool,
  show_version: bool,
  print_usage: bool,
  print_extra_usage: bool,
  to_stdout: bool,
  dry_run: bool,
}

const SOURCE_LAUNCHER: &str = "jdk.compiler/com.sun.tools.javac.launcher.SourceLauncher";
const HELPER: &str = "sun/launcher/LauncherHelper";
const JDK_JAVA_OPTIONS: &str = "JDK_JAVA_OPTIONS";

fn refuse(message: String) -> Refusal { Refusal { to_stderr: message, ..Default::default() } }

fn is_class_path_option(name: &str) -> bool { matches!(name, "-classpath" | "-cp" | "--class-path") }
fn is_launcher_option(name: &str) -> bool { is_class_path_option(name) || matches!(name, "--module" | "-m" | "--describe-module" | "-d" | "--source") }
fn is_module_option(name: &str) -> bool {
  matches!(name, "--module-path" | "-p" | "--upgrade-module-path" | "--add-modules" | "--enable-native-access" | "--limit-modules"
    | "--add-exports" | "--add-opens" | "--add-reads" | "--patch-module")
}
fn is_long_module_option(name: &str) -> bool { name.strip_suffix('=').is_some_and(is_module_option) }

fn is_source_file(name: &str) -> bool { name.ends_with(".java") && std::path::Path::new(name).exists() }

/// JLI_PreprocessArg: `@FILE` stands for the options in it, up to the main class.
#[derive(Default)]
struct ArgumentFiles {
  is_value_expected: bool,
  has_main_class: bool,
  is_stopped: bool,
}

impl ArgumentFiles {
  /// checkArg
  fn check(&mut self, word: &str) {
    if word.starts_with('-') {
      // What follows -jar and -m is taken for the main class.
      self.is_value_expected = (is_module_option(word) || is_launcher_option(word)) && !matches!(word, "--module" | "-m");
      if word == "--disable-@files" { self.is_stopped = true; }
      if word.starts_with("--module=") { self.has_main_class = true; }
    } else {
      if !self.is_value_expected { self.has_main_class = true; }
      self.is_value_expected = false;
    }
  }

  fn expand(&mut self, word: String) -> Result<Vec<String>, Refusal> {
    if self.has_main_class { return Ok(vec![word]); }
    let words = match word.strip_prefix('@') {
      Some(rest) if !self.is_stopped && !rest.is_empty() => {
        if rest.starts_with('@') { vec![rest.to_owned()] } else {
          let text = std::fs::read(rest).map_err(|_| refuse(format!("Error: could not open `{rest}'")))?;
          split_argument_file(&String::from_utf8_lossy(&text))
        }
      }
      _ => vec![word],
    };
    for word in &words { self.check(word); }
    Ok(words)
  }
}

/// readArgFile
fn split_argument_file(text: &str) -> Vec<String> {
  let is_space = |c: char| matches!(c, ' ' | '\n' | '\r' | '\t' | '\x0c');
  let (mut words, mut word, mut quote) = (vec![], None::<String>, None);
  let mut chars = text.chars().peekable();
  while let Some(c) = chars.next() {
    match quote {
      Some(q) if c == q => quote = None,
      Some(_) => match c {
        '\\' => match chars.next() {
          // The word goes on after the white space of the next line.
          Some('\n' | '\r') => while chars.next_if(|&c| is_space(c)).is_some() {},
          Some(escaped) => word.get_or_insert_default().push(match escaped { 'n' => '\n', 'r' => '\r', 't' => '\t', 'f' => '\x0c', other => other }),
          None => {}
        },
        '\n' | '\r' => { words.extend(word.take()); quote = None; }
        _ => word.get_or_insert_default().push(c),
      },
      None if is_space(c) => words.extend(word.take()),
      None => match c {
        '#' => { words.extend(word.take()); while chars.next_if(|&c| c != '\n' && c != '\r').is_some() {} }
        '"' | '\'' => { quote = Some(c); word.get_or_insert_default(); }
        _ => word.get_or_insert_default().push(c),
      },
    }
  }
  words.extend(word);
  words
}

/// isTerminalOpt: with these the launcher does something else than to run a class.
fn is_terminal_option(word: &str) -> bool {
  word.starts_with("--module=") || matches!(word, "-jar" | "-m" | "--module" | "--dry-run" | "-h" | "-?" | "-help" | "--help" | "-X" | "--help-extra"
    | "-version" | "--version" | "-fullversion" | "--full-version")
}

/// The command line with its argument files, after what JDK_JAVA_OPTIONS adds.
pub(crate) fn expand(command_line: Vec<String>) -> Result<Vec<String>, Refusal> {
  let mut files = ArgumentFiles::default();
  let mut words = vec![];
  if let Ok(options) = std::env::var(JDK_JAVA_OPTIONS) {
    eprintln!("NOTE: Picked up {JDK_JAVA_OPTIONS}: {options}");
    let options = split_options(&options).ok_or_else(|| refuse(format!("Error: Unmatched quote in environment variable {JDK_JAVA_OPTIONS}")))?;
    for option in options {
      let expanded = files.expand(option.clone())?;
      if let Some(bad) = expanded.iter().find(|w| is_terminal_option(w)) {
        let place = if expanded.len() == 1 && *bad == option { String::new() } else { format!(" in {option}") };
        return Err(refuse(format!("Error: Option {bad}{place} is not allowed in environment variable {JDK_JAVA_OPTIONS}")));
      }
      words.extend(expanded);
      if files.has_main_class { return Err(refuse(format!("Error: Cannot specify main class in environment variable {JDK_JAVA_OPTIONS}"))); }
    }
  }
  for word in command_line { words.extend(files.expand(word)?); }
  Ok(words)
}

/// ParseArguments: what to do, and the options of the VM.
pub(crate) fn parse(command_line: Vec<String>) -> Result<(Launch, Vec<String>), Refusal> {
  let mut launch = Launch::default();
  let mut options = vec![];
  let mut has_class_path = false;
  let mut set_class_path = |options: &mut Vec<String>, path: &str| {
    options.push(format!("-Djava.class.path={}", expand_wildcards(path)));
    has_class_path = true;
  };
  if let Ok(path) = std::env::var("CLASSPATH") { set_class_path(&mut options, &path); }

  let mut words = command_line.into_iter().peekable();
  let mut last = String::new();
  while let Some(word) = words.next_if(|word| word.starts_with('-')) {
    // GetOpt
    let mut value = None;
    let has_own_value = is_launcher_option(&word) || is_module_option(&word);
    if has_own_value { value = words.next_if(|next| !next.starts_with('-')); }
    let (name, long_value) = match word.split_once('=') {
      Some((name, value)) if word.starts_with("--") => (name, Some(value.to_owned())),
      _ => (word.as_str(), None),
    };
    let value = value.or(long_value.clone());
    let filled = value.clone().filter(|v| !v.is_empty());
    let need = |what: &str| refuse(format!("Error: {word} requires {what}"));
    let mut set_mode = |mode: Mode| {
      if launch.mode == Mode::Source { return Err(refuse(format!("Error: Option {word} is not allowed with --source"))); }
      launch.mode = mode;
      Ok(())
    };
    match name {
      "-jar" => {
        if words.peek().is_none() { return Err(need("jar file specification")); }
        set_mode(Mode::Jar)?;
      }
      "--module" | "-m" => {
        let value = filled.ok_or_else(|| need("module name"))?;
        options.push(format!("-Djdk.module.main={}", value.split('/').next().unwrap_or_default()));
        set_mode(Mode::Module)?;
        launch.what = Some(value);
        break;
      }
      "--source" => {
        let value = filled.ok_or_else(|| need("source version"))?;
        launch.mode = Mode::Source;
        options.push(format!("-Djdk.internal.javac.source={value}"));
      }
      "-cp" | "-classpath" | "--class-path" => {
        set_class_path(&mut options, &value.ok_or_else(|| need("class path specification"))?);
        if launch.mode != Mode::Source { launch.mode = Mode::Class; }
      }
      "--list-modules" => launch.list_modules = true,
      "--show-resolved-modules" => launch.show_resolved_modules = true,
      "--validate-modules" => { options.push("-Djdk.module.validation=true".into()); launch.validate_modules = true; }
      "--describe-module" | "-d" => launch.describe_module = Some(value.ok_or_else(|| need("module name"))?),
      "-p" | "--module-path" | "--upgrade-module-path" if filled.is_none() && long_value.is_none() => return Err(need("module path specification")),
      _ if filled.is_none() && (is_module_option(name) || is_long_module_option(&word)) => return Err(need("modules to be specified")),
      _ if is_module_option(name) => options.push(format!("{}={}", if name == "-p" { "--module-path" } else { name }, filled.unwrap_or_default())),
      "-help" | "-h" | "-?" | "--help" => { launch.print_usage = true; launch.to_stdout = word == "--help"; return Ok((launch, options)); }
      "-version" | "--version" => { launch.print_version = true; launch.to_stdout = word == "--version"; return Ok((launch, options)); }
      "-X" | "--help-extra" => { launch.print_extra_usage = true; launch.to_stdout = word == "--help-extra"; return Ok((launch, options)); }
      "-showversion" => launch.show_version = true,
      "--show-version" => { launch.show_version = true; launch.to_stdout = true; }
      "--dry-run" => launch.dry_run = true,
      _ if word == "-XshowSettings" || word.starts_with("-XshowSettings:") => launch.show_settings = Some(word.clone()),
      "-Xdiag" => options.push("-Dsun.java.launcher.diag=true".into()),
      "--show-module-resolution" => options.push("-Djdk.module.showModuleResolution=true".into()),
      "-fullversion" | "--full-version" => {
        let version = jdk_runtime_version(java_home()).map_err(|e| refuse(e.to_string()))?;
        if word == "-fullversion" { eprintln!("openjdk full version \"{version}\""); } else { println!("openjdk {version}"); }
        std::process::exit(0);
      }
      "-verbosegc" => options.push("-verbose:gc".into()),
      "-debug" => eprintln!("Warning: -debug option is deprecated and may be removed in a future release."),
      "-noclassgc" => options.push("-Xnoclassgc".into()),
      "-Xfuture" => {
        eprintln!("Warning: -Xfuture option is deprecated and may be removed in a future release.");
        options.push("-Xverify:all".into());
      }
      "-verify" => options.push("-Xverify:all".into()),
      "-verifyremote" => options.push("-Xverify:remote".into()),
      "-noverify" => options.push("-Xverify:none".into()),
      "-checksource" | "-cs" | "-noasyncgc" => eprintln!("Warning: {word} option is no longer supported."),
      "--disable-@files" => {}
      _ if word.starts_with("-splash:") => {}
      // ProcessPlatformOption
      "-server" => {}
      _ if ["-ss", "-oss", "-ms", "-mx"].iter().any(|old| word.starts_with(old)) => options.push(format!("-X{}", &word[1..])),
      _ => {
        match word.strip_prefix("-Djava.class.path=") { Some(path) => set_class_path(&mut options, path), None => options.push(word.clone()) }
      }
    }
  }

  if launch.what.is_none() {
    if let Some(what) = words.next() { last.clone_from(&what); launch.what = Some(what); }
  }
  launch.arguments = words.collect();
  if launch.what.is_some() {
    if launch.mode == Mode::Unknown {
      if !has_class_path { options.push("-Djava.class.path=.".into()); }
      launch.mode = Mode::Class;
    }
    if launch.mode == Mode::Class && is_source_file(&last) { launch.mode = Mode::Source; }
  }
  if launch.mode == Mode::Source {
    options.push("--add-modules=ALL-DEFAULT".into());
    if let Some(file) = launch.what.replace(SOURCE_LAUNCHER.to_owned()) { launch.arguments.insert(0, file); }
  }
  if let Some(what) = &launch.what {
    if launch.mode == Mode::Jar { options.push(format!("-Djava.class.path={}", expand_wildcards(what))); }
    // SetJavaCommandLineProp
    let command: Vec<&str> = std::iter::once(what).chain(&launch.arguments).map(String::as_str).collect();
    options.push(format!("-Dsun.java.command={}", command.join(" ")));
  }
  options.push("-Dsun.java.launcher=SUN_STANDARD".into());
  Ok((launch, options))
}

/// An exception is pending, which `finish` reports.
struct Thrown;

impl Launch {
  /// JLI_ParseManifest: a jar has to have a manifest.
  pub(crate) fn check_jar(&self) -> Result<(), Refusal> {
    let Some(jar) = self.what.as_ref().filter(|_| self.mode == Mode::Jar) else { return Ok(()) };
    if std::fs::File::open(jar).is_err() { return Err(refuse(format!("Error: Unable to access jarfile {jar}"))); }
    if !ZipArchive::open(jar).is_ok_and(|zip| zip.contains("META-INF/MANIFEST.MF")) { return Err(refuse(format!("Error: Invalid or corrupt jarfile {jar}"))); }
    Ok(())
  }

  /// JavaMain. The result is what the process exits with.
  pub(crate) fn run(self, jvm: &mut JVM) -> i32 {
    let (Ok(code) | Err(code)) = self.run_main(jvm);
    // LEAVE(): DetachCurrentThread, so that others can join the main thread, and DestroyJavaVM
    jvm.main_thread.exit(ExitType::JniDetach);
    if let Some(thread) = RegisteredThread::attach_current(&jvm.shared, Some("DestroyJavaVM"), 0, false) { thread.destroy_vm(); }
    code
  }

  fn run_main(&self, jvm: &mut JVM) -> Result<i32, i32> {
    let failed = |_: Thrown| 1;
    if let Some(option) = &self.show_settings {
      let option = string(jvm, option).map_err(failed)?;
      let max = crate::runtime::gc::gc_threshold();
      let initial = crate::runtime::arguments::flags().InitialHeapSize.unwrap_or(0);
      let sizes = [initial, crate::runtime::arguments::flags().MaxHeapSize.map_or(0, |_| max), 0].map(|size| Slot::long(size as i64));
      helper(jvm, "showSettings", "(ZLjava/lang/String;JJJ)V", &[Slot::int(1), option, sizes[0], sizes[1], sizes[2]]).map_err(failed)?;
    }
    if self.show_resolved_modules { helper(jvm, "showResolvedModules", "()V", &[]).map_err(failed)?; }
    if self.list_modules { return helper(jvm, "listModules", "()V", &[]).map(|_| 0).map_err(failed); }
    if let Some(module) = &self.describe_module {
      let module = string(jvm, module).map_err(failed)?;
      return helper(jvm, "describeModule", "(Ljava/lang/String;)V", &[module]).map(|_| 0).map_err(failed);
    }
    let to_stderr = Slot::int(!self.to_stdout as i32);
    if self.print_version || self.show_version {
      call(jvm, "java/lang/VersionProps", if self.show_version { "println" } else { "print" }, "(Z)V", &[to_stderr]).map_err(|_| 0)?;
      if self.print_version { return Ok(0); }
    }
    if self.validate_modules { return Ok(0); }
    let Some(what) = self.what.as_ref().filter(|_| !self.print_usage && !self.print_extra_usage) else {
      self.print_usage_message(jvm).map_err(failed)?;
      return Ok(if self.print_usage || self.print_extra_usage { 0 } else { 1 });
    };

    let what = string(jvm, what).map_err(failed)?;
    let class = helper(jvm, "checkAndLoadMain", "(ZILjava/lang/String;)Ljava/lang/Class;", &[Slot::int(1), Slot::int(self.mode as i32), what]).map_err(failed)?;
    if class.is_null() { return Err(1); }
    let class = or_throw(jvm, |jvm| vm!(jvm, heap).mirror_name(class.as_ref()).map(str::to_owned)).map_err(failed)?;
    let arguments = or_throw(jvm, |jvm| {
      let mut elements = vec![];
      for argument in &self.arguments { elements.push(Slot::obj_ref(vm!(jvm, heap).alloc_string(vm_mut!(jvm, class_loader), argument)?)); }
      vm!(jvm, heap).alloc_array("java/lang/String", elements, self.arguments.len()).map(Slot::obj_ref)
    }).map_err(failed)?;
    if self.dry_run { return Ok(0); }
    invoke_main(jvm, &class, arguments).map_err(failed)?;
    Ok(0)
  }

  /// PrintUsage
  fn print_usage_message(&self, jvm: &mut JVM) -> Result<(), Thrown> {
    let to_stderr = Slot::int(!self.to_stdout as i32);
    if self.print_extra_usage { return helper(jvm, "printXUsageMessage", "(Z)V", &[to_stderr]).map(drop); }
    if !self.print_usage { return helper(jvm, "printConciseUsageMessage", "(Z)V", &[Slot::int(1)]).map(drop); }
    let program = string(jvm, "java")?;
    helper(jvm, "initHelpMessage", "(Ljava/lang/String;)V", &[program])?;
    helper(jvm, "printHelpMessage", "(Z)V", &[to_stderr]).map(drop)
  }
}

fn or_throw<T>(jvm: &mut JVM, f: impl FnOnce(&mut JVM) -> Result<T>) -> Result<T, Thrown> {
  let result = f(jvm);
  if jvm.main_thread.pending_exception.is_some() { return Err(Thrown); }
  result.map_err(|e| {
    let exception = jvm.report_to_exception(&e).0;
    jvm.main_thread.pending_exception = Some(exception);
    Thrown
  })
}

fn string(jvm: &mut JVM, text: &str) -> Result<Slot, Thrown> {
  or_throw(jvm, |jvm| vm!(jvm, heap).alloc_string(vm_mut!(jvm, class_loader), text).map(Slot::obj_ref))
}

/// CallStaticMethod
fn call(jvm: &mut JVM, class: &str, method: &str, descriptor: &str, arguments: &[Slot]) -> Result<Slot, Thrown> {
  or_throw(jvm, |jvm| {
    // Its initialization can move what the arguments refer to.
    let types = crate::utils::get_argument_classnames(descriptor);
    let roots: Vec<_> = arguments.iter().zip(&types).map(|(a, t)| (!crate::runtime::types::is_primitive(t)).then(|| jvm.gc_root(a.as_ref()))).collect();
    jvm.init_class(class)?;
    let arguments: Vec<Slot> = arguments.iter().zip(&roots).map(|(a, r)| r.as_ref().map_or(*a, |r| Slot::obj_ref(r.get()))).collect();
    jvm.call_and_resolve_method(class, method, descriptor, &arguments)
  })
}

fn helper(jvm: &mut JVM, method: &str, descriptor: &str, arguments: &[Slot]) -> Result<Slot, Thrown> { call(jvm, HELPER, method, descriptor, arguments) }

/// invokeStaticMainWithArgs and its variants
fn invoke_main(jvm: &mut JVM, class: &str, arguments: Slot) -> Result<(), Thrown> {
  or_throw(jvm, |jvm| {
    let arguments = jvm.gc_root(arguments.as_ref());
    let [is_static, has_no_arguments] = ["isStaticMain", "noArgMain"].map(|field| vm!(jvm, class_loader).get_static_field(HELPER, field).is_ok_and(|v| v.as_int() != 0));
    jvm.init_class(class)?;
    let mut slots = vec![];
    let mut object = None;
    if !is_static {
      let new = jvm.new_instance(class)?;
      let new = jvm.gc_root(new);
      jvm.call_and_resolve_method(class, "<init>", "()V", &[Slot::obj_ref(new.get())])?;
      if jvm.main_thread.pending_exception.is_some() { return Ok(()); }
      object = Some(new);
    }
    slots.extend(object.map(|o| Slot::obj_ref(o.get())));
    let descriptor = if has_no_arguments { "()V" } else { slots.push(Slot::obj_ref(arguments.get())); "([Ljava/lang/String;)V" };
    // It can be inherited.
    let method = vm!(jvm, class_loader).resolve_method_ptr(class, "main", descriptor, false)
      .ok_or_else(|| color_eyre::eyre::eyre!("LauncherHelper found a main method in {class}"))?;
    // SAFETY: methods and classes stay as long as the VM.
    let holder = unsafe { &*(*method).holder() }.get_name();
    jvm.push_frame_from_class(holder, "main", descriptor, &slots)?;
    jvm.run_dispatch()
  })
}

#[cfg(test)]
mod tests {
  use super::*;

  fn parsed(line: &str) -> (Launch, Vec<String>) { parse(split_options(line).unwrap()).ok().unwrap() }
  fn refusal(line: &str) -> String { parse(split_options(line).unwrap()).unwrap_err().to_stderr }

  #[test]
  fn the_program_gets_what_follows_its_name() {
    let (launch, options) = parsed("-Xint -cp a:b -Dx=1=2 a.b.Main -Xcomp -cp c");
    assert_eq!((launch.mode, launch.what.as_deref(), launch.arguments), (Mode::Class, Some("a.b.Main"), vec!["-Xcomp".into(), "-cp".into(), "c".into()]));
    assert_eq!(options, ["-Xint", "-Djava.class.path=a:b", "-Dx=1=2", "-Dsun.java.command=a.b.Main -Xcomp -cp c", "-Dsun.java.launcher=SUN_STANDARD"]);
    // The options may follow -jar.
    let (launch, options) = parsed("-jar -Xmx1g x.jar --nogui");
    assert_eq!((launch.mode, launch.what.as_deref(), launch.arguments), (Mode::Jar, Some("x.jar"), vec!["--nogui".into()]));
    assert_eq!(options[..2], ["-Xmx1g", "-Djava.class.path=x.jar"]);
  }

  #[test]
  fn modules() {
    let (launch, options) = parsed("-p mods --add-modules a,b --add-opens=d/e=f --module m/p.Main x");
    assert_eq!((launch.mode, launch.what.as_deref(), launch.arguments), (Mode::Module, Some("m/p.Main"), vec!["x".into()]));
    assert_eq!(options[..4], ["--module-path=mods", "--add-modules=a,b", "--add-opens=d/e=f", "-Djdk.module.main=m"]);
  }

  #[test]
  fn wrong_options_are_refused() {
    assert_eq!(refusal("-jar"), "Error: -jar requires jar file specification");
    assert_eq!(refusal("-cp"), "Error: -cp requires class path specification");
    assert_eq!(refusal("-p"), "Error: -p requires module path specification");
    assert_eq!(refusal("--add-modules -Xint A"), "Error: --add-modules requires modules to be specified");
    assert_eq!(refusal("-m"), "Error: -m requires module name");
  }

  #[test]
  fn argument_files() {
    assert_eq!(split_argument_file("-cp a # comment\n\"b c\\\\d\" 'e\\\n   f'g\\h\n"), ["-cp", "a", "b c\\d", "efg\\h"]);
  }
}
