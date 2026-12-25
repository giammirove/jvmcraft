//! The programs of tests/classes/programs do the same on jvmcraft as on HotSpot.

mod common;

use common::{hotspot_command, jvmcraft_command, run, Outcome};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const PROGRAMS: &[&str] = &["tests/classes/programs"];
/// Log4j, JNA and OSHI are among the libraries of the server.
const WITH_MINECRAFT: &[&str] = &["tests/classes/programs", "local/minecraft/server_classes"];

/// Without the identity hash code of `Object.toString`, as in java.lang.Object@1b6d3586.
fn without_hash_codes(text: &str) -> String {
    let mut parts = text.split('@');
    let mut result = parts.next().unwrap().to_owned();
    for part in parts {
        result.push('@');
        result.push_str(part.trim_start_matches(|c| matches!(c, '0'..='9' | 'a'..='f')));
    }
    result
}

fn outcomes(classes: &[&str], class: &str) -> [(Outcome, String); 2] {
    for directory in classes { assert!(std::path::Path::new(directory).exists(), "{directory}: run scripts/setup-minecraft-tests.sh"); }
    [hotspot_command(classes, &[], class, &[]), jvmcraft_command(classes, &[], class, &[])].map(|mut command| run(&mut command))
}

fn prints_the_same(classes: &[&str], class: &str) {
    let [expected, actual] = outcomes(classes, class).map(|(o, stderr)| ((without_hash_codes(&o.stdout), o.exit_code), stderr));
    assert_eq!(actual.0, expected.0, "jvmcraft: {class}\n{}\nHotSpot:\n{}", actual.1, expected.1);
}

/// For those that print times, addresses or random numbers.
fn exits_the_same(classes: &[&str], class: &str) {
    let [expected, actual] = outcomes(classes, class);
    assert_eq!(actual.0.exit_code, expected.0.exit_code, "jvmcraft: {class}\n{}\n{}\nHotSpot:\n{}", actual.0.stdout, actual.1, expected.1);
}

macro_rules! programs {
    ($name:ident, $check:ident, $classes:ident: $($class:ident)*) => {
        #[allow(non_snake_case)]
        mod $name { $(#[test] fn $class() { super::$check(super::$classes, stringify!($class)) })* }
    };
}

programs! { print, prints_the_same, PROGRAMS:
    AnnotationDefaultTest AnnotationTest ArenaCloseTest AtomicTest CallSitesTest ChannelErrorsTest CHMRemoveTest CHMResizeTest CHMRetryTest
    CatchTest CatchTest2 ClinitFailTest ComparatorTest ComputeIfAbsentTest ComputeTest
    ConcatTest ConcurrentHashMapTest ConsumerArgTest Ctor6Test CtorDBBR CtorDBBR2 CtorDBBR3
    CtorDBBR4 CtorDBBR5 CtorDBBR6 CtorDeep CtorExact CtorLongTest CtorMemSeg CtorReflect
    CtorSpread DataInputFileTest DataInputTest ExcTest FilesTest FieldOffsets FieldSetComplexTest
    FieldSetManyTest FieldSetReflectTest FieldSetTest ForeignTest GetInterfacesTest GsonReadTest
    HashCodeTest HiddenClassDefine HiddenClassTest IdentityKeyTest LambdaCaptureArgTest
    LambdaCaptureTest LambdaGenTest LambdaIntCaptureTest LambdaMapTest LambdaTest LineSepTest
    LocaleTest LockTest Log4jFactoryTest LogInitTest LogMgrTest LogTest LogTest2 LogTest4
    LogTest5 LogTest6 LongArgTest MHAsTypeSetterTest MHTypeTest MappedFileTest ParametersTest MemoizerTest MethodRefTest
    NestedIndyTest NullInvokeTest OffsetTest PkgPrivateCtorTest PluginDatTest PrivTest
    PrivateLambdaTest StreamPositions ProviderTest ProxyInheritTest ProxyMethodTest ProxyTest
    ReflectConstructorTest ReflectInvokeTest ReflectTest2 ResourceBundleTest ResourceTest
    ServiceTest SimpleReflect SimpleTest SpeedTest2 StaticLoggerTest StreamLambdaTest
    StringConcatTest TLTest TLTest2 ThreadTest UdpTest UnsafeFieldTest VmEntryTest XmlDomTest
    HostNamesTest ZipTest
}

programs! { exit, exits_the_same, PROGRAMS:
    DateFmtTest GenSigTest GenericWildcardTest Log4jMXBeanTest MXBeanTest MethodResolveTest
    ProcessExecTest RegexTest SimpleDateFmtTest
}

programs! { minecraft_print, prints_the_same, WITH_MINECRAFT:
    BulkReadTest CFReleaseTest FrameworkTest JnaCFStringTest JnaCallbackTest JnaHostProcTest
    JnaIOKitDeepTest JnaIOKitTest JnaOshiTest JnaSplitTest JnaStructCallTest
    JnaSysctlStructTest JnaVersionTest JnaVmStatTest MachHostTest OshiCpuInfoTest ProxyGenTest
    SysctlDirectTest SysctlTest
}

programs! { minecraft_exit, exits_the_same, WITH_MINECRAFT:
    JnaMemTest JnaStructTest Log4jDateTest Log4jInjectTest Log4jPatternTest Log4jTest
    Log4jXmlTest OshiCpuTest OshiExecTest OshiProcessorTest OshiTest SLF4JTest SysctlJnaTest
}

#[test]
fn in_a_package() {
    prints_the_same(PROGRAMS, "print.Print");
    prints_the_same(PROGRAMS, "print.StringConcat");
}

/// Stopped if the test fails.
struct Process(Child);

impl Process {
    fn start(mut command: Command) -> Process {
        Process(command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What server and client print, without the port.
fn send_lines(command: impl Fn(&[&str], &[&str], &str, &[&str]) -> Command) -> [String; 2] {
    let mut server = Process::start(command(PROGRAMS, &[], "SocketServer", &[]));
    let mut from_server = BufReader::new(server.0.stdout.take().unwrap());
    let mut printed = String::new();
    while !printed.contains("Waiting") { assert_ne!(from_server.read_line(&mut printed).unwrap(), 0, "{printed}"); }
    let started = printed.lines().find_map(|l| l.strip_prefix("Server started on port ")).expect("a port").to_owned();
    printed = printed.replacen(&started, "PORT", 1);
    let mut client = Process::start(command(PROGRAMS, &[], "SocketClient", &[&started]));
    client.0.stdin.take().unwrap().write_all(b"Hello\nWorld\nJVMCraft\nOver\n").unwrap();
    let mut from_client = client.0.stdout.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut client = String::new();
        from_client.read_to_string(&mut client).unwrap();
        from_server.read_to_string(&mut printed).unwrap();
        let _ = sender.send([printed, client]);
    });
    receiver.recv_timeout(Duration::from_secs(60)).expect("server and client end")
}

#[test]
fn sockets() {
    let expected = send_lines(hotspot_command);
    assert!(expected[0].contains("Hello\nWorld\nJVMCraft\nOver\nClosing connection\n"), "{expected:?}");
    assert_eq!(send_lines(jvmcraft_command), expected);
}
