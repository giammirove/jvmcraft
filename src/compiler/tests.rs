//! The compiler infrastructure with a compiler of its own: it compiles methods
//! that return one of their parameters, or the sum of two ints.

use super::asm::x86_64::{Alu, Assembler, Mem, Reg, Xmm};
use super::ci::bytecode_stream::{Bytecode, BytecodeStream};
use super::ci::signature::{BasicType, Signature};
use super::method_data::ProfileKind;
use super::runtime::Environment;
use super::runtime::stubs::{java_calling_convention, ArgLocation};
use super::{code::nmethod::CompiledCode, Bailout, CompLevel, Compiler};
use crate::class_loader::methods::MethodInfo;
use crate::runtime::{jvm::JVM, types::Slot};
use crate::compiler::broker::CompileReason;
use crate::runtime::jvm::{vm, vm_mut};

struct LeafCompiler;

const IADD: u8 = 0x60;
const IRETURN: u8 = 0xac;
const ARETURN: u8 = 0xb0;

/// The local variable that a load instruction loads.
fn loaded_local(b: &Bytecode) -> Option<usize> {
    match b.op {
        0x15..=0x19 => Some(b.operands[0] as usize),
        0x1a..=0x2d => Some((b.op - 0x1a) as usize % 4),
        _ => None,
    }
}

impl Compiler for LeafCompiler {
    fn compile(&self, method: &MethodInfo, _level: CompLevel, _osr_bci: Option<usize>, _env: &Environment) -> Result<CompiledCode, Bailout> {
        const UNSUPPORTED: Bailout = "not a leaf that LeafCompiler knows";
        let code: Vec<_> = BytecodeStream::new(method.get_code().ok_or(UNSUPPORTED)?.get_code_vec()).collect();
        let signature = Signature::of(method);
        let (places, _) = java_calling_convention(&signature.params);
        let place = |load: &Bytecode| {
            let local = loaded_local(load).ok_or(UNSUPPORTED)?;
            let mut slot = 0;
            signature.params.iter().zip(&places).find_map(|(p, &place)| {
                slot += p.size();
                (slot - p.size() == local).then_some((*p, place))
            }).ok_or(UNSUPPORTED)
        };

        let mut a = Assembler::default();
        match &code[..] {
            [load, Bytecode { op: IRETURN..=ARETURN, .. }] => match place(load)? {
                (_, ArgLocation::Int(r)) => a.mov(true, Reg::Rax, r),
                (_, ArgLocation::Float(Xmm(0))) => {}
                (BasicType::Float, ArgLocation::Stack(n)) => a.load_fp(false, Xmm(0), Mem::new(Reg::Rsp, 8 + 8 * n as i32)),
                (BasicType::Double, ArgLocation::Stack(n)) => a.load_fp(true, Xmm(0), Mem::new(Reg::Rsp, 8 + 8 * n as i32)),
                (_, ArgLocation::Stack(n)) => a.mov(true, Reg::Rax, Mem::new(Reg::Rsp, 8 + 8 * n as i32)),
                _ => return Err(UNSUPPORTED),
            },
            [x, y, Bytecode { op: IADD, .. }, Bytecode { op: IRETURN, .. }] => {
                let (ArgLocation::Int(x), ArgLocation::Int(y)) = (place(x)?.1, place(y)?.1) else { return Err(UNSUPPORTED) };
                a.mov(true, Reg::Rax, x);
                a.alu(false, Alu::Add, Reg::Rax, y);
            }
            _ => return Err(UNSUPPORTED),
        }
        a.ret();
        Ok(CompiledCode { code: a.finish(), ..Default::default() })
    }
}

/// Hot methods get compiled in the background and give the same results.
#[test]
fn test_calls_to_compiled_code() {
    // C1 is the compiler then.
    if crate::compiler::options::is_enabled() { return; }
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    jvm.start_compilers([Box::new(LeafCompiler), Box::new(super::c2::C2)]).unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestCompiledCalls", "run", "()I", &[]).unwrap();
    assert_eq!(r, Slot::int(0));

    let class = vm!(jvm, class_loader).get("TestCompiledCalls").unwrap();
    for (name, desc) in [("add", "(II)I"), ("ninth", "(JIDIIJIII)I"), ("lastDouble", "(DFDDDDDDD)D"),
                         ("secondFloat", "(IF)F"), ("secondLong", "(DJ)J"), ("self", "(I)Ljava/lang/Object;")] {
        let method = vm!(jvm, class_loader).resolve_method_ptr(class.get_name(), name, desc, true).unwrap();
        assert!(compiles(&mut jvm, unsafe { &*method }), "{name} is still interpreted");
    }
}

/// Leaf methods with every kind of arithmetic, loops and many live values.
#[test]
fn test_c1_arithmetic() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Arith", "run", "(I)J", &[Slot::int(20)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::long(1156148210929517340));

    let class = vm!(jvm, class_loader).get("TestC1Arith").unwrap();
    // The others are small: they are parts of `run`.
    for (name, desc) in [("nested", "(I)J"), ("switchLoop", "(I)I"), ("manyInts", "(IIIIIIIII)I"), ("manyDoubles", "(DDDDDDDDDDI)D")] {
        let method = vm!(jvm, class_loader).resolve_method_ptr(class.get_name(), name, desc, true).unwrap();
        assert!(compiles(&mut jvm, unsafe { &*method }), "{name} is still interpreted");
    }
}

/// Whether the compiler can compile the method. The policy may not have asked for it, if
/// the queue was long or if the callers have the method inlined.
fn compiles(jvm: &mut JVM, method: &MethodInfo) -> bool { compiles_at(jvm, method, CompLevel::Simple) }
fn compiles_at(jvm: &mut JVM, method: &MethodInfo, level: CompLevel) -> bool {
    let start = std::time::Instant::now();
    while method.compilation.comp_level() != level {
        if start.elapsed().as_secs() >= 20 { return false; }
        // Nothing happens if it is queued already, which can be for another level.
        vm!(jvm, compile_broker).as_ref().unwrap().compile_method(method, level, None, CompileReason::Whitebox);
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    true
}

/// Leaf methods with fields, arrays, allocation, type checks and exceptions; then
/// again with a collection at every poll and allocation, for the oop maps.
#[test]
fn test_c1_memory() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    let requested = crate::compiler::options::is_enabled();
    // Makes compiled code call the VM each time.
    if !requested {
        vm_mut!(jvm, heap).gc.stress_compiled = true;
        jvm.start_compiler().unwrap();
        vm_mut!(jvm, heap).gc.stress_compiled = false;
    }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // What HotSpot computes.
    for (rounds, digest) in [(500, -987239819776984373), (2, 483861245127242635)] {
        let r = jvm.call_and_resolve_method("TestC1Memory", "run", "(II)J", &[Slot::int(rounds), Slot::int(1)]).unwrap();
        assert_eq!(r, Slot::long(digest));
        vm_mut!(jvm, heap).gc.stress_compiled |= !requested;
    }

    for (name, desc) in [("putAll", "(LTestC1Memory$Fields;ZBCSIJFDLjava/lang/Object;)V"), ("putStatics", "(ZBCSIJFDLjava/lang/Object;)V"), ("matrix", "(I)[[I"),
                         ("kinds", "(II)Ljava/lang/Object;"), ("is", "(Ljava/lang/Object;)I"), ("toD9", "(Ljava/lang/Object;)LTestC1Memory$D9;"),
                         ("store", "([Ljava/lang/Object;ILjava/lang/Object;)V"), ("divide", "(JJ)J")] {
        let method = vm!(jvm, class_loader).resolve_method_ptr("TestC1Memory", name, desc, true).unwrap();
        // With -Xcomp the first call may find classes that aren't loaded.
        assert!(requested || compiles(&mut jvm, unsafe { &*method }), "{name} is still interpreted");
    }
}

/// Calls of every kind, exceptions and their handlers, locking and stack overflow;
/// then again with a collection at every poll and allocation.
#[test]
fn test_c1_calls() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    let requested = crate::compiler::options::is_enabled();
    if !requested {
        vm_mut!(jvm, heap).gc.stress_compiled = true;
        jvm.start_compiler().unwrap();
        vm_mut!(jvm, heap).gc.stress_compiled = false;
    }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // What HotSpot computes.
    for (rounds, digest) in [(400, -597598633), (40, 1660853867)] {
        let r = jvm.call_and_resolve_method("TestC1Calls", "digest", "(I)I", &[Slot::int(rounds)]).unwrap();
        assert_eq!(r, Slot::int(digest));
        vm_mut!(jvm, heap).gc.stress_compiled |= !requested;
    }

    for (name, desc) in [("callMany", "(I)J"), ("fib", "(I)I"), ("virtuals", "(LTestC1Calls$Base;I)I"), ("loopCatch", "(I)I"), ("nested", "(I)I"),
                         ("add", "(I)I"), ("addTotal", "(I)I"), ("block", "(Ljava/lang/Object;I)I"), ("grid", "(II)I")] {
        let method = vm!(jvm, class_loader).resolve_method_ptr("TestC1Calls", name, desc, true).unwrap();
        assert!(requested || compiles(&mut jvm, unsafe { &*method }), "{name} is still interpreted");
    }
}

/// What code of level 3 counts (tests/classes/TestC1Profile.java), for i from 0 to 999.
#[test]
fn test_c1_profile() {
    // Other code of the method would run.
    if crate::compiler::options::is_enabled() { return; }
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    jvm.start_compiler().unwrap();
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let drive = |jvm: &mut JVM, n| jvm.call_and_resolve_method("TestC1Profile", "drive", "(I)I", &[Slot::int(n)]).unwrap();
    // Resolves what the code uses.
    drive(&mut jvm, 60);
    let mut method = |name, desc| unsafe { &*vm!(jvm, class_loader).resolve_method_ptr("TestC1Profile", name, desc, true).unwrap() };
    let work = method("work", "(LTestC1Profile$Shape;Ljava/lang/Object;I)I");
    let small = method("small", "(I)I");
    assert!(compiles_at(&mut jvm, work, CompLevel::FullProfile));
    assert_eq!(drive(&mut jvm, 1000), Slot::int(1535459716));

    let data = work.compilation.data().expect("a profile");
    assert!(data.would_profile());
    let profiles: Vec<_> = BytecodeStream::new(work.get_code().unwrap().get_code_vec()).filter_map(|b| data.at(b.bci)).collect();
    let of = |wanted: fn(ProfileKind) -> bool| profiles.iter().filter(move |p| wanted(p.kind));
    // Not a multiple of 4; the end of the loop; not a String.
    let branches: Vec<_> = of(|k| k == ProfileKind::Branch).map(|p| (p.taken(), p.not_taken())).collect();
    assert_eq!(branches, [(750, 250), (1000, 3000), (750, 250)]);
    let switches: Vec<Vec<u64>> = of(|k| matches!(k, ProfileKind::MultiBranch { .. })).map(|p| {
        let ProfileKind::MultiBranch { cases } = p.kind else { unreachable!() };
        (0..cases).map(|i| p.case_count(i)).chain([p.count()]).collect()
    }).collect();
    assert_eq!(switches, [vec![200, 200, 200, 400], vec![334, 333, 333]]);
    let classes: Vec<_> = of(|k| k == ProfileKind::ReceiverType).map(|p| {
        let seen: Vec<_> = p.receivers().into_iter().map(|(class, count)| (class.get_name(), count)).collect();
        (seen, p.count(), p.null_seen())
    }).collect();
    assert_eq!(classes, [(vec![("TestC1Profile$A", 600), ("TestC1Profile$B", 300)], 100, false),
        (vec![("java/lang/String", 250), ("java/lang/Integer", 250)], 0, true)]);
    assert_eq!(of(|k| k == ProfileKind::Counter).map(|p| p.count()).collect::<Vec<_>>(), [1000]);
    assert_eq!((data.invocations.count(), data.backedges.count()), (1000, 3000));
    // Inlined, but counted.
    assert_eq!(small.compilation.data().expect("a profile").invocations.count(), 1000);
}

/// Loops that go on in compiled code.
#[test]
fn test_c1_osr() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Osr", "digest", "(I)I", &[Slot::int(400_000)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::int(1937725840));

    for (name, desc) in [("ints", "(I)I"), ("doubles", "(IJDI)D"), ("nested", "(I)I"), ("handlers", "(I)I"), ("switches", "(I)I")] {
        let method = vm!(jvm, class_loader).resolve_method_ptr("TestC1Osr", name, desc, true).unwrap();
        let state = &unsafe { &*method }.compilation;
        // C2's code can be gone: it doesn't expect a loop to end that never has. Only compiled
        // code counts in the profile.
        let was_compiled = state.osr_comp_level() != CompLevel::None || state.data().is_some_and(|d| d.backedges.count() > 0);
        assert!(crate::compiler::options::is_enabled() || was_compiled, "{name} is still interpreted");
    }
}

/// An array class isn't public and has no package: what counts is the class of its elements. One that
/// seems inaccessible is a trap at each use.
#[test]
fn arrays_are_as_accessible_as_their_elements() {
    use super::ci::{constant_pool::ConstantPool, Ci};
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    let arrays = ["[I", "[[D", "[Ljava/lang/String;", "[Ljava/util/HashMap$Node;"];
    for name in arrays.iter().chain(&["java/util/HashMap", "java/lang/Thread"]) { vm_mut!(jvm, class_loader).load_class(name).unwrap(); }
    let vm = Ci::new(vm!(jvm, class_loader), vm!(jvm, erroneous_classes), std::sync::Arc::clone(&jvm.vm.world));
    let is_accessible = |holder: &str, name: &str| {
        let pool = ConstantPool { vm: &vm, holder: vm.loaded_class(holder).unwrap() };
        pool.accessible_class(name).is_ok()
    };
    for name in arrays { assert!(is_accessible("java/util/HashMap", name), "{name}"); }
    assert!(!is_accessible("java/lang/Thread", "[Ljava/util/HashMap$Node;"));
}

/// Node.sum calls Node.value directly, until Late, which overrides it, is initialized.
#[test]
fn a_class_loaded_later_invalidates_code() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let mut walk = |late: bool| jvm.call_and_resolve_method("TestC1Dependencies", "walk", "(IZ)I", &[Slot::int(20_000), Slot::int(late as i32)]).unwrap();
    assert_eq!(walk(false), Slot::int(1_000_000));
    assert_eq!(walk(true), Slot::int(10_900_000));
    assert_eq!(walk(false), Slot::int(1_000_000));
}

#[test]
fn test_c1_inlining() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Inlining", "digest", "(I)I", &[Slot::int(20_000)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::int(551650826));
}

#[test]
fn test_c1_math() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Math", "digest", "(I)J", &[Slot::int(5000)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::long(-4326468899938025485));
}

#[test]
fn test_c1_sync() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Sync", "digest", "(I)J", &[Slot::int(5000)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::long(-1746373049681865585));
}

#[test]
fn test_c1_method_handles() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1MethodHandles", "digest", "(I)J", &[Slot::int(3000)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::long(-7840319232986330176));
}

#[test]
fn test_c1_call_sites() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let sites = vm!(jvm, heap).alloc_byte_array(&std::fs::read("tests/classes/TestC1CallSites$Sites.class").unwrap());
    let r = jvm.call_and_resolve_method("TestC1CallSites", "digest", "(I[B)J", &[Slot::int(1000), Slot::obj_ref(sites)]).unwrap();
    // What HotSpot computes.
    assert_eq!(r, Slot::long(-3235625797459548134));
}

#[test]
fn test_c1_optimizations() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Optimizations", "digest", "(I)J", &[Slot::int(1000)]).unwrap();
    // What HotSpot's interpreter computes. Its C1 crashes: it drops range checks that can fail.
    assert_eq!(r, Slot::long(-4947097697406773832));
}

#[test]
fn test_c1_intrinsics() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // What HotSpot computes in this order.
    for (n, expected) in [(17, -6976711157739649294), (100, 4757945154314712522), (1000, 1254846627114299132)] {
        let r = jvm.call_and_resolve_method("TestC1Intrinsics", "digest", "(I)J", &[Slot::int(n)]).unwrap();
        assert_eq!(r, Slot::long(expected));
    }
}

#[test]
fn test_c1_receivers() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    // What HotSpot computes: with one class for each interface, and then with two.
    for (several, expected) in [(false, -4538531635271451368), (true, -4049423171173860656)] {
        let r = jvm.call_and_resolve_method("TestC1Receivers", "digest", "(IZ)J", &[Slot::int(3000), Slot::int(several as i32)]).unwrap();
        assert_eq!(r, Slot::long(expected));
    }
}

#[test]
fn test_c1_exceptions() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let r = jvm.call_and_resolve_method("TestC1Exceptions", "digest", "(I)J", &[Slot::int(6000)]).unwrap();
    assert_eq!(r, Slot::long(3367807502634638725));
}

#[test]
fn test_c1_call_linking() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let code = vm!(jvm, heap).alloc_byte_array(&std::fs::read("tests/classes/TestC1CallLinking$Calls.class").unwrap());
    // What HotSpot computes.
    let r = jvm.call_and_resolve_method("TestC1CallLinking", "digest", "(II[B)J", &[Slot::int(40), Slot::int(700), Slot::obj_ref(code)]).unwrap();
    assert_eq!(r, Slot::long(3001852509200657860));
}
