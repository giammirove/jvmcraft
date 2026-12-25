#![feature(c_variadic)]
#![feature(explicit_tail_calls, fn_align)]
#![allow(incomplete_features)]
mod class_loader;
#[cfg(jit)]
mod compiler;
mod launcher;
mod native;
mod os_memory;
mod os_net;
mod os_process;
mod runtime;
mod utils;
#[cfg(test)]
mod vm_tests;

use class_loader::class_file;
use color_eyre::eyre::Result;
use runtime::arguments::{self, Arguments, Refusal};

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
  let (launch, options) = launcher::expand(words).and_then(launcher::parse).unwrap_or_else(|e| refuse(e));
  launch.check_jar().unwrap_or_else(|e| refuse(e));
  let arguments = Arguments::parse(options).unwrap_or_else(|e| refuse(e));
  let filter = arguments.log;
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

  let mut jvm = runtime::jvm::JVM::build(vec![])?;
  #[cfg(jit)]
  if compiler::options::is_enabled() { jvm.start_compiler()?; }
  jvm.set_logging_handle(handle);
  std::process::exit(launch.run(&mut jvm))
}
