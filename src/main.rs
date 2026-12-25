#![feature(c_variadic)]
#![feature(explicit_tail_calls, fn_align)]
#![allow(incomplete_features)]
mod class_loader;
#[cfg(jit)]
mod compiler;
mod native;
mod os_memory;
mod os_net;
mod os_process;
mod runtime;
mod utils;
#[cfg(test)]
mod vm_tests;

use class_loader::class_file;
use color_eyre::eyre::{eyre, Result};
use runtime::jvm::{vm, vm_mut};
use runtime::arguments::{self, Arguments, Refusal, Task, USAGE};

use std::sync::{Arc, Mutex};
use tracing_subscriber::reload;
use tracing_subscriber::{fmt, layer::SubscriberExt, util::SubscriberInitExt};

fn main() -> Result<()> {
  // Install a panic hook BEFORE anything else so we capture panics in
  // extern "C" callbacks (which abort the process via panic_cannot_unwind
  // and would otherwise leave no usable trace because the abort can fire
  // before stderr drains). Write a one-line summary + backtrace to
  // /tmp/jvmcraft_panic.log and to stderr (with explicit flush) so the
  // operator sees both.
  let default_hook = std::panic::take_hook();
  std::panic::set_hook(Box::new(move |info| {
    let msg = format!("{}", info);
    let bt = std::backtrace::Backtrace::force_capture();
    let full = format!("[PANIC HOOK]\n{}\n--- backtrace ---\n{}\n", msg, bt);
    if let Ok(mut f) = std::fs::OpenOptions::new()
      .create(true)
      .append(true)
      .open("/tmp/jvmcraft_panic.log")
    {
      use std::io::Write;
      let _ = f.write_all(full.as_bytes());
      let _ = f.flush();
    }
    // Also try stderr — may be lost if the abort fires before drain, but
    // when it works it's the fastest path to the operator.
    eprintln!("{}", full);
    use std::io::Write;
    let _ = std::io::stderr().flush();
    // Chain to default hook (does its own pretty-print under color_eyre).
    default_hook(info);
  }));

  // Run on a thread with 64MB stack — like HotSpot, the interpreter recurses
  // on the native stack for each Java method call. Minecraft's deep <clinit>
  // chains (500+ classes) need more than macOS's default 8MB.
  let builder = std::thread::Builder::new()
    .name("jvm-main".into())
    .stack_size(64 * 1024 * 1024);
  let handle = builder.spawn(|| {
    match jvm_main() {
      Ok(never) => match never {},
      Err(e) => { eprintln!("[JVM] Fatal: {}", e); std::process::exit(1); }
    }
  }).expect("failed to spawn JVM main thread");
  handle.join().unwrap();
  Ok(())
}

fn jvm_main() -> Result<std::convert::Infallible> {
  let words = std::env::args_os().skip(1).map(|word| word.to_string_lossy().into_owned()).collect();
  let refuse = |refusal: Refusal| -> ! {
    if !refusal.to_stdout.is_empty() { println!("{}", refusal.to_stdout); }
    if !refusal.to_stderr.is_empty() { eprintln!("{}", refusal.to_stderr); }
    std::process::exit(1)
  };
  let (mut arguments, task, program_args) = Arguments::parse(words).unwrap_or_else(|e| refuse(e));

  // Of what is run: the class, its method with a descriptor, and whether that gets the arguments.
  let version = "java/lang/VersionProps";
  let (class_name, method_name, descriptor) = match task {
    Task::Help { to_stderr } => {
      if to_stderr { eprintln!("{USAGE}") } else { println!("{USAGE}") }
      std::process::exit(0);
    }
    // ShowJavaVersion
    Task::Version { .. } => (version.to_owned(), "print", "(Z)V"),
    Task::Jar(ref jar) => {
      let resolved = resolve_jar(jar)?;
      // The jar alone, if the rest comes from its manifest: the class library reads that too.
      if resolved.is_plain { arguments.properties.push(("java.class.path".to_owned(), jar.clone())); }
      arguments.class_path = resolved.class_path;
      for package in &resolved.add_exports { arguments.add_module_property("addexports", package); }
      for package in &resolved.add_opens { arguments.add_module_property("addopens", package); }
      (resolved.main_class.replace('.', "/"), "main", "([Ljava/lang/String;)V")
    }
    Task::Run(ref class) => {
      // As the class library has it: without a class path it is the current directory.
      if arguments.class_path.is_empty() { arguments.class_path = ".".to_owned(); }
      (class.clone(), "main", "([Ljava/lang/String;)V")
    }
  };
  let filter = arguments.log;
  let class_path = arguments.class_path.clone();
  arguments::publish(arguments);
  arguments::check_jdk().unwrap_or_else(|e| refuse(e));
  arguments::print_final_flags()?;

  let (reload_filter, reload_handle) = reload::Layer::new(filter);

  let fmt_layer = fmt::layer()
    .without_time()
    .with_file(false)
    .with_target(false)
    .with_line_number(false);

  tracing_subscriber::registry()
    .with(reload_filter)
    .with(fmt_layer)
    .init();

  let handle = Arc::new(Mutex::new(reload_handle));

  let mut jvm = runtime::jvm::JVM::build(&class_path, vec![])?;
  #[cfg(jit)]
  if compiler::options::is_enabled() { jvm.start_compiler()?; }
  jvm.set_logging_handle(handle);

  let initialized = jvm.initialize_main_class(&class_name, method_name, descriptor);
  let main_args = match task {
    Task::Version { to_stderr } => vec![runtime::types::Slot::int(to_stderr as i32)],
    _ => {
      let mut elements = Vec::new();
      for arg in &program_args {
        elements.push(runtime::types::Slot::obj_ref(vm!(jvm, heap).alloc_string(vm_mut!(jvm, class_loader), arg)?));
      }
      vec![runtime::types::Slot::obj_ref(vm!(jvm, heap).alloc_array("Ljava/lang/String;", elements, program_args.len())?)]
    }
  };

  let result = if initialized {
    jvm.push_frame_from_class(&class_name, method_name, descriptor, &main_args)?;
    jvm.run_dispatch()
  } else {
    Ok(())
  };

  // The launcher's LEAVE(): DetachCurrentThread and DestroyJavaVM, then exit with 1 if main threw.
  let uncaught = jvm.main_thread.pending_exception.take();
  let threw = !initialized || result.is_err() || uncaught.is_some();
  if let Some(exception) = uncaught { jvm.main_thread.dispatch_uncaught_exception(exception); }
  jvm.main_thread.destroy_vm();
  if let Err(e) = result { eprintln!("[JVM] Fatal: {}", e); }
  std::process::exit(threw as i32);
}

struct ResolvedJar {
  /// Not one of Minecraft's bundles.
  is_plain: bool,
  class_path: String,
  main_class: String,
  /// MODULE/PACKAGE=ALL-UNNAMED each
  add_opens: Vec<String>,
  add_exports: Vec<String>,
}

/// Resolve `-jar <file>`.
///
/// Two forms:
///  * A Minecraft *bundler* jar (manifest has `Bundler-Format`): the manifest's
///    Main-Class is a launcher that unpacks a version jar + libraries and runs
///    the real server. We do exactly that — expand the bundle to a sibling
///    cache dir and build the multi-jar classpath from the bundler's own
///    `META-INF/classpath-joined` manifest, with the real main class from
///    `META-INF/main-class`. This mirrors net.minecraft.bundler.Main 1:1
///    (it also just extracts + builds a URLClassLoader over the same jars).
///  * A normal executable jar: classpath is the jar itself (+ any `Class-Path`
///    manifest entries, resolved relative to the jar), main class from
///    `Main-Class`.
fn resolve_jar(jar_path: &str) -> Result<ResolvedJar> {
  use class_loader::zip::ZipArchive;
  // As the launcher says it.
  let fail = |message: String| -> ! { eprintln!("{message}"); std::process::exit(1) };
  if !std::path::Path::new(jar_path).is_file() { fail(format!("Error: Unable to access jarfile {jar_path}")); }
  let z = ZipArchive::open(jar_path).unwrap_or_else(|_| fail(format!("Error: Invalid or corrupt jarfile {jar_path}")));
  let manifest = z
    .read_text("META-INF/MANIFEST.MF")
    .ok_or_else(|| eyre!("-jar {jar_path}: no META-INF/MANIFEST.MF"))?
    // A long line goes on after a line break and a space.
    .replace("\r\n", "\n")
    .replace("\n ", "");
  let mf = |key: &str| -> Option<String> {
    for line in manifest.lines() {
      if let Some(v) = line.strip_prefix(&format!("{key}:")) {
        return Some(v.trim().to_string());
      }
    }
    None
  };
  // LauncherHelper.addExportsAndOpens
  let packages = |key: &str| -> Vec<String> {
    mf(key).unwrap_or_default().split_whitespace().map(|package| format!("{package}=ALL-UNNAMED")).collect()
  };

  let jar_abs = std::fs::canonicalize(jar_path)
    .map(|p| p.to_string_lossy().into_owned())
    .unwrap_or_else(|_| jar_path.to_string());
  let jar_dir = std::path::Path::new(&jar_abs)
    .parent()
    .map(|p| p.to_path_buf())
    .unwrap_or_else(|| std::path::PathBuf::from("."));

  // ── Minecraft bundler jar ────────────────────────────────────────────────
  if mf("Bundler-Format").is_some() || z.contains("META-INF/classpath-joined") {
    // Extract the bundle once to a sibling cache dir (idempotent).
    let cache = jar_dir.join("bundler");
    let base = cache.join("META-INF");
    if !base.join("classpath-joined").is_file() {
      eprintln!("[JVM] -jar: unpacking bundler → {}", cache.display());
      z.extract_all(cache.to_str().unwrap())
        .map_err(|e| eyre!("-jar {jar_path}: unpack failed: {e}"))?;
    }
    let base_s = base.to_string_lossy();
    let main_class = std::fs::read_to_string(base.join("main-class"))
      .map_err(|e| eyre!("-jar {jar_path}: no META-INF/main-class: {e}"))?
      .trim()
      .to_owned();
    // version jar: 3rd tab-field of versions.list, relative to versions/.
    let versions_list = std::fs::read_to_string(base.join("versions.list"))
      .unwrap_or_default();
    let ver_rel = versions_list
      .lines()
      .next()
      .and_then(|l| l.split('\t').nth(2))
      .ok_or_else(|| eyre!("-jar {jar_path}: empty versions.list"))?;
    let ver_jar = base.join("versions").join(ver_rel);
    // library jars: ';'-separated, relative to META-INF/.
    let joined = std::fs::read_to_string(base.join("classpath-joined"))
      .unwrap_or_default();
    let mut cp = vec![ver_jar.to_string_lossy().into_owned()];
    for rel in joined.split(';').filter(|s| !s.is_empty()) {
      cp.push(format!("{base_s}/{rel}"));
    }
    return Ok(ResolvedJar { is_plain: false, class_path: cp.join(":"), main_class, add_opens: packages("Add-Opens"), add_exports: packages("Add-Exports") });
  }

  // ── Normal executable jar ────────────────────────────────────────────────
  let main_class = mf("Main-Class")
    .unwrap_or_else(|| fail(format!("no main manifest attribute, in {jar_path}")));
  let mut cp = vec![jar_abs.clone()];
  // Class-Path entries are space-separated, relative to the jar's directory.
  if let Some(class_path) = mf("Class-Path") {
    for e in class_path.split_whitespace() {
      cp.push(jar_dir.join(e).to_string_lossy().into_owned());
    }
  }
  Ok(ResolvedJar { is_plain: true, class_path: cp.join(":"), main_class, add_opens: packages("Add-Opens"), add_exports: packages("Add-Exports") })
}
