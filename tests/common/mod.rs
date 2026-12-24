//! Runs a Java method with jvmcraft and with HotSpot, each in a process of its own, and
//! compares what they print; or runs a Java program that checks itself. VM_OPTIONS has more
//! options for jvmcraft (-Xint etc.).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Also for a build with checks that compiles everything.
const TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub stdout: String,
    pub exit_code: Option<i32>,
}

fn read_all(mut from: impl Read + Send + 'static) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        from.read_to_end(&mut bytes).expect("the output of the program");
        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// What the program prints to stdout with its exit code, and what to stderr.
pub fn run(command: &mut Command) -> (Outcome, String) {
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()
        .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    let stdout = read_all(child.stdout.take().unwrap());
    let stderr = read_all(child.stderr.take().unwrap());
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() { break Some(status); }
        if start.elapsed() > TIMEOUT {
            child.kill().unwrap();
            child.wait().unwrap();
            break None;
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let (stdout, stderr) = (stdout.join().unwrap(), stderr.join().unwrap());
    let Some(status) = status else { panic!("{command:?} still runs after {TIMEOUT:?}\n{stdout}\n{stderr}") };
    (Outcome { stdout, exit_code: status.code() }, stderr)
}

fn root() -> &'static Path { Path::new(env!("CARGO_MANIFEST_DIR")) }

fn jdk() -> PathBuf { std::env::var_os("JHOME").map_or(root().join("runtime/openjdk-25"), PathBuf::from) }

/// Paths of the class path, from the root of the repository.
fn class_path(entries: &[&str]) -> String {
    entries.iter().map(|entry| root().join(entry).to_str().unwrap().to_owned()).collect::<Vec<_>>().join(":")
}

pub fn hotspot_command(classes: &[&str], options: &[&str], class: &str, args: &[&str]) -> Command {
    // Without its file in /tmp, about which it may print a warning.
    let mut command = Command::new(jdk().join("bin/java"));
    // Fields lie in an object as they do in jvmcraft, which Unsafe shows. JDK 23 has no such option.
    command.args(["-XX:-UsePerfData", "-XX:+IgnoreUnrecognizedVMOptions", "-XX:+UseCompactObjectHeaders"]).args(options).arg("-cp").arg(class_path(classes)).arg(class).args(args);
    command
}

pub fn jvmcraft_command(classes: &[&str], options: &[&str], class: &str, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_jvmcraft"));
    let more = std::env::var("VM_OPTIONS").unwrap_or_default();
    command.args(more.split_whitespace()).args(options).arg("-cp").arg(class_path(classes)).arg(class).args(args);
    command
}

fn hotspot(class: &str, args: &[&str]) -> (Outcome, String) { run(&mut hotspot_command(&["tests/classes"], &[], class, args)) }

fn jvmcraft(class: &str, args: &[&str]) -> (Outcome, String) { run(&mut jvmcraft_command(&["tests/classes"], &[], class, args)) }

/// `CLASS.METHOD()` checks itself and returns 1. It must do so on HotSpot, and on jvmcraft too.
#[allow(dead_code)] // each file in tests/ is a program with a copy of this module
pub fn returns_1(class: &str, method: &str) {
    for (jvm, (outcome, stderr)) in [("HotSpot", hotspot("TestCaller", &[class, method])), ("jvmcraft", jvmcraft("TestCaller", &[class, method]))] {
        assert_eq!(outcome, Outcome { stdout: "1\n".into(), exit_code: Some(0) }, "{jvm}: {class}.{method}\n{stderr}");
    }
}

/// `CLASS.METHOD()` prints and returns the same on jvmcraft as on HotSpot.
#[allow(dead_code)]
pub fn same_as_hotspot(class: &str, method: &str) { prints_the_same("TestCaller", &[class, method]) }

/// The program prints the same on jvmcraft as on HotSpot.
#[allow(dead_code)]
pub fn prints_the_same(class: &str, args: &[&str]) {
    let (expected, stderr) = hotspot(class, args);
    assert_eq!(expected.exit_code, Some(0), "HotSpot: {class} {args:?}\n{stderr}");
    let (outcome, stderr) = jvmcraft(class, args);
    assert_eq!(outcome, expected, "jvmcraft: {class} {args:?}\n{stderr}");
}

/// The program checks itself: an exception in `main` makes the exit code 1.
#[allow(dead_code)]
pub fn succeeds(options: &[&str], class: &str, args: &[&str]) {
    let (outcome, stderr) = run(&mut jvmcraft_command(&["tests/classes"], options, class, args));
    assert_eq!(outcome.exit_code, Some(0), "{options:?} {class} {args:?}\n{}\n{stderr}", outcome.stdout);
}

/// A test for each method, called `CLASS::METHOD`, with the function above that checks it.
#[macro_export]
macro_rules! java_tests {
    ($check:ident: $($class:ident $(in $package:literal)? { $($method:ident)* })*) => {
        $(#[allow(non_snake_case)] mod $class {
            const CLASS: &str = concat!($($package, ".",)? stringify!($class));
            $(#[test] fn $method() { $crate::common::$check(CLASS, stringify!($method)); })*
        })*
    };
}
