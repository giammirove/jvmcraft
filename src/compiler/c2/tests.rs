//! The graph means the same as the bytecodes, before and after its rules are applied: an
//! evaluator of graphs, against the interpreter. And so does the code.

use super::graph::{Extra, Graph, NodeId, Op, VectorOp};
use super::loops;
use super::parse::Parser;
use super::types::{Kind, Type};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::compiler::runtime::vm_calls::TrapReason;
use crate::compiler::{broker::CompileReason, CompLevel};
use crate::runtime::jvm::JVM;
use crate::runtime::types::Slot;
use crate::runtime::jvm::vm;
use fxhash::FxHashMap as HashMap;

#[derive(Debug, PartialEq)]
enum End {
    Return(Option<u64>),
    Trap(usize),
    /// A check of a loop before it: what comes then the interpreter knows.
    Predicate,
    TooLong,
}

struct Evaluator<'a> { g: &'a Graph, args: &'a [u64], phis: HashMap<NodeId, u64>, known: HashMap<NodeId, u64>, vectors: HashMap<NodeId, Vec<u64>>, vector_phis: HashMap<NodeId, Vec<u64>> }

impl Evaluator<'_> {
    /// Bits of a value; those of an int are sign-extended.
    fn eval(&mut self, n: NodeId) -> u64 {
        if let Some(&v) = self.known.get(&n) { return v; }
        let node = self.g.node(n);
        let ins = node.ins.clone();
        let v = match node.op {
            Op::Phi => return self.phis[&n],
            Op::Param(i) => self.args[i as usize],
            Op::ParsePredicate => 1,
            Op::Con => node.declared.constant_bits().expect("a value"),
            Op::CMove(_) => if self.eval(ins[1]) == 0 { self.eval(ins[2]) } else { self.eval(ins[3]) },
            Op::Cast(_) => self.eval(ins[1]),
            Op::Vector(VectorOp::First) => self.elements(ins[1])[0],
            op => {
                let operands: Vec<_> = ins[1..].iter().map(|&i| { let v = self.eval(i); typed(self.kind(i), v) }).collect();
                apply(op, node.declared, &operands)
            }
        };
        self.known.insert(n, v);
        v
    }
    fn kind(&self, n: NodeId) -> Kind { self.g.node(n).declared.kind().expect("a number") }

    /// The elements of a vector, each by the rules for single values.
    fn elements(&mut self, n: NodeId) -> Vec<u64> {
        if let Some(v) = self.vectors.get(&n) { return v.clone(); }
        let node = self.g.node(n);
        if node.op == Op::Phi { return self.vector_phis[&n].clone(); }
        let (Kind::Vector(lane, count), Op::Vector(op)) = (self.kind(n), node.op) else { panic!("{:?} has no elements", node.op) };
        let (kind, x) = (lane.kind(), node.ins[1]);
        let mut each = |op: Op, by: Option<u8>| -> Vec<u64> {
            let mut operands: Vec<_> = node.ins[1..].iter().map(|&i| {
                let Kind::Vector(lane, _) = self.kind(i) else { panic!("a vector of a number") };
                self.elements(i).into_iter().map(|v| typed(lane.kind(), v)).collect::<Vec<_>>()
            }).collect();
            operands.extend(by.map(|by| vec![Type::int(by as i32); count as usize]));
            (0..count as usize).map(|i| apply(op, Type::any(kind), &operands.iter().map(|o| o[i]).collect::<Vec<_>>())).collect()
        };
        let v = match op {
            VectorOp::Add => each(Op::Add(kind), None), VectorOp::Sub => each(Op::Sub(kind), None), VectorOp::Mul => each(Op::Mul(kind), None),
            VectorOp::Div => each(Op::Div(kind), None), VectorOp::And => each(Op::And(kind), None), VectorOp::Or => each(Op::Or(kind), None),
            VectorOp::Xor => each(Op::Xor(kind), None), VectorOp::Min => each(Op::Min(kind), None), VectorOp::Max => each(Op::Max(kind), None),
            VectorOp::Shl(by) => each(Op::Shl(kind), Some(by)), VectorOp::Shr(by) => each(Op::Shr(kind), Some(by)), VectorOp::Ushr(by) => each(Op::Ushr(kind), Some(by)),
            VectorOp::Convert { .. } => {
                let Kind::Vector(from, _) = self.kind(x) else { panic!("a vector of a number") };
                self.elements(x).into_iter().map(|v| apply(Op::Convert(from.kind(), kind), Type::any(kind), &[typed(from.kind(), v)])).collect()
            }
            VectorOp::Equal | VectorOp::Greater => {
                let (x, y) = (self.elements(x), self.elements(node.ins[2]));
                let signed = |v: u64| if kind == Kind::Long { v as i64 } else { v as i32 as i64 };
                x.into_iter().zip(y).map(|(x, y)| if op == VectorOp::Equal && signed(x) == signed(y) || op == VectorOp::Greater && signed(x) > signed(y) { u64::MAX } else { 0 }).collect()
            }
            VectorOp::Blend => {
                let (mask, no, yes) = (self.elements(x), self.elements(node.ins[2]), self.elements(node.ins[3]));
                mask.into_iter().zip(no.into_iter().zip(yes)).map(|(m, (no, yes))| if m == 0 { no } else { yes }).collect()
            }
            VectorOp::Replicate => vec![self.eval(x); count as usize],
            VectorOp::Index(by) => { let first = self.eval(x) as i32; (0..count as i32).map(|i| first.wrapping_add(i * by as i32) as i64 as u64).collect() }
            VectorOp::Upper => self.elements(x).split_off(count as usize),
            VectorOp::Shuffle(order) => {
                let v = self.elements(x);
                // By ints, of which a long is two.
                let ints = 1 << (lane.log2_size() - 2);
                (0..count as usize).map(|i| v[(order as usize >> (2 * i * ints) & 3) / ints]).collect()
            }
            VectorOp::Sqrt | VectorOp::First => panic!("{op:?} in a method on numbers"),
        };
        self.vectors.insert(n, v.clone());
        v
    }

    fn run(&mut self) -> End {
        let g = self.g;
        let mut at = g.start;
        for _ in 0..4_000 {
            let next = |g: &Graph, wanted: &dyn Fn(Op) -> bool| {
                let users: Vec<_> = g.outs(at).iter().copied().filter(|&u| g.op(u).is_cfg() && g.op(u) != Op::Root && wanted(g.op(u))).collect();
                let [next] = users[..] else { panic!("control goes from {at:?} to {users:?}\n{}", g.dump()) };
                next
            };
            let to = match g.op(at) {
                Op::Return => return End::Return(g.node(at).ins.get(2).copied().map(|v| self.eval(v))),
                Op::Trap => {
                    let Extra::Trap(reason, state) = &g.node(at).extra else { panic!("a trap without a state") };
                    if matches!(reason, TrapReason::Predicate | TrapReason::LoopLimit) { return End::Predicate; }
                    return End::Trap(state[0].bci);
                }
                Op::If => { let taken = self.eval(g.input(at, 1)) != 0; next(g, &|op| op == Op::IfProj(taken)) }
                _ => next(g, &|_| true),
            };
            if g.op(to).is_region() {
                let path = g.node(to).ins.iter().position(|&i| i == at).expect("a path");
                let phis = g.outs(to).iter().copied().filter(|&p| g.op(p) == Op::Phi && g.node(p).declared.kind().is_some());
                let (vectors, phis): (Vec<_>, Vec<_>) = phis.partition(|&p| matches!(self.kind(p), Kind::Vector(..)));
                let elements: Vec<_> = vectors.iter().map(|&p| self.elements(g.input(p, path))).collect();
                let values: Vec<_> = phis.iter().map(|&p| self.eval(g.input(p, path))).collect();
                self.phis.extend(phis.into_iter().zip(values));
                self.known.clear();
                self.vectors.clear();
                self.vector_phis.extend(vectors.into_iter().zip(elements));
            }
            at = to;
        }
        End::TooLong
    }
}

fn typed(kind: Kind, v: u64) -> Type {
    match kind {
        Kind::Int => Type::int(v as i32),
        Kind::Long => Type::integer(Kind::Long, v as i64),
        Kind::Float => Type::Float(Some(v as u32)),
        Kind::Double => Type::Double(Some(v)),
        kind => panic!("a {kind:?} in a method on numbers"),
    }
}
/// By the rules for constants, which the interpreter confirms.
fn apply(op: Op, declared: Type, operands: &[Type]) -> u64 {
    let mut one = Graph::new();
    let mut ins = vec![NodeId::NONE];
    for &ty in operands { ins.push(one.add(Op::Con, &[], ty)); }
    let r = one.add(op, &ins, declared);
    one.value(r).constant_bits().unwrap_or_else(|| panic!("no result of {op:?} of {operands:?}"))
}

/// Whether it computes with nothing but its arguments, as far as it is resolved.
fn is_on_numbers(g: &Graph) -> bool {
    g.nodes.iter().all(|n| !matches!(n.op, Op::Load(..) | Op::Store(..) | Op::Call | Op::MemBar(_) | Op::Math(_))
        && !matches!(n.extra, Extra::Trap(TrapReason::Unresolved, _)) && !matches!(n.ty, Type::Ref(_)))
}

fn evaluate(g: &Graph, args: &[u64]) -> End { Evaluator { g, args, phis: HashMap::default(), known: HashMap::default(), vectors: HashMap::default(), vector_phis: HashMap::default() }.run() }

const LONGS: [i64; 14] = [0, 1, -1, 2, 7, -8, 31, 100, 65536, i32::MAX as i64, i32::MIN as i64, 1 << 40, i64::MAX, i64::MIN];
const DOUBLES: [f64; 10] = [0.0, -0.0, 1.0, -1.5, 0.1, 1e10, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1e300];

/// `small`: the letter of the type in the descriptor, for one that is narrower than an int.
fn argument(ty: BasicType, small: u8, i: usize) -> (Slot, u64) {
    let (l, d) = (LONGS[i % LONGS.len()], DOUBLES[i % DOUBLES.len()]);
    match ty {
        BasicType::Int => {
            let v = match small { b'Z' => l as i32 & 1, b'B' => l as i8 as i32, b'C' => l as u16 as i32, b'S' => l as i16 as i32, _ => l as i32 };
            (Slot::int(v), v as i64 as u64)
        }
        BasicType::Long => (Slot(l as u64), l as u64),
        BasicType::Float => (Slot((d as f32).to_bits() as u64), (d as f32).to_bits() as u64),
        _ => (Slot(d.to_bits()), d.to_bits()),
    }
}

/// Every method of these classes that C2 can parse.
#[test]
fn graphs_and_code_mean_what_the_bytecodes_mean() {
    let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
    if !crate::compiler::options::is_enabled() { jvm.start_compiler().unwrap(); }
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let (mut parsed, mut runs, mut refused) = (0, 0, HashMap::<&str, usize>::default());
    for class in ["TestC1Arith", "TestC1Math", "TestC1Osr", "TestC1Optimizations", "TestC2Arith", "TestC2Numbers"] {
        let methods: Vec<(String, String)> = {
            jvm.init_class(class).unwrap();
            let class = vm!(jvm, class_loader).get(class).unwrap();
            class.get_methods().iter().filter(|m| m.is_static() && m.get_code().is_some() && m.get_name() != "<clinit>")
                .map(|m| (m.get_name().to_string(), m.get_descriptor().to_string())).collect()
        };
        for (name, descriptor) in methods {
            let method: &MethodInfo = unsafe { &*vm!(jvm, class_loader).resolve_method_ptr(class, &name, &descriptor, true).unwrap() };
            let broker = vm!(jvm, compile_broker).as_ref().unwrap();
            let raw = match Parser::parse(method, broker.vm(), None) { Ok(p) => p.graph, Err(e) => { *refused.entry(e).or_default() += 1; continue } };
            if !is_on_numbers(&raw) { *refused.entry("objects or calls").or_default() += 1; continue; }
            let mut optimized = Parser::parse(method, broker.vm(), None).unwrap().graph;
            optimized.remove_useless();
            optimized.verify();
            optimized.optimize().unwrap();
            loops::optimize(&mut optimized, broker.vm()).unwrap();
            optimized.verify();
            parsed += 1;
            let signature = Signature::of(method);
            let mut results: Vec<(Vec<Slot>, End)> = vec![];
            for round in 0..60 {
                let values: Vec<_> = signature.params.iter().enumerate().map(|(i, &ty)| argument(ty, descriptor.as_bytes()[1 + i], round * (2 * i + 1) + round / 14 * i)).collect();
                let args: Vec<u64> = values.iter().map(|v| v.1).collect();
                let expected = evaluate(&raw, &args);
                let what = || format!("{class}.{name}{descriptor} of {args:x?}");
                let is_nan = |v: u64| match signature.result {
                    BasicType::Float => f32::from_bits(v as u32).is_nan(), BasicType::Double => f64::from_bits(v).is_nan(), _ => false };
                let is_same = |x: &End, y: &End| x == y || matches!((x, y), (End::Predicate, _) | (_, End::TooLong)) || matches!((x, y), (End::Return(Some(x)), End::Return(Some(y))) if is_nan(*x) && is_nan(*y));
                let result = evaluate(&optimized, &args);
                assert!(is_same(&result, &expected), "{}: {result:x?} instead of {expected:x?}\n{}", what(), optimized.dump());
                runs += 1;
                // With other numbers a loop can run for minutes.
                if expected == End::TooLong { continue; }
                // As the interpreter has them, on its stack.
                let stack = values.iter().zip(&signature.params).flat_map(|(v, ty)| std::iter::repeat_n(v.0, ty.size())).collect();
                results.push((stack, result));
                let End::Return(value) = expected else { continue };
                let slots: Vec<Slot> = values.iter().map(|v| v.0).collect();
                let slot = jvm.call_and_resolve_method(class, &name, &descriptor, &slots).unwrap();
                let interpreted = match signature.result {
                    BasicType::Void => None,
                    BasicType::Int => Some(slot.0 as i32 as i64 as u64),
                    BasicType::Float => Some(slot.0 as u32 as u64),
                    _ => Some(slot.0),
                };
                assert!(is_same(&End::Return(value), &End::Return(interpreted)), "{}: {value:x?}, but interpreted {interpreted:x?}", what());
            }

            vm!(jvm, compile_broker).as_ref().unwrap().compile_method(method, CompLevel::FullOptimization, None, CompileReason::Whitebox);
            let start = std::time::Instant::now();
            while method.compilation.comp_level() != CompLevel::FullOptimization {
                assert!(start.elapsed().as_secs() < 20, "{class}.{name}{descriptor} isn't compiled:\n{}", optimized.dump());
                std::thread::yield_now();
            }
            // A trap invalidates the code, so one of them comes last.
            let (returned, trapped): (Vec<_>, Vec<_>) = results.into_iter().partition(|(_, end)| matches!(end, End::Return(_)));
            let first_trap = trapped.into_iter().find(|(_, end)| matches!(end, End::Trap(_)));
            let nmethod = unsafe { method.compilation.code().as_ref() }.expect("compiled");
            for (stack, end) in returned.into_iter().chain(first_trap) {
                let bits = unsafe { nmethod.call(stack.as_ptr(), &raw mut *jvm) };
                let is_trapped = jvm.pending_exception.take().is_some();
                let value = match signature.result {
                    BasicType::Void => None,
                    BasicType::Int => Some(bits as i32 as i64 as u64),
                    BasicType::Float => Some(bits as u32 as u64),
                    _ => Some(bits),
                };
                let is_nan = |v: u64| if signature.result == BasicType::Float { f32::from_bits(v as u32).is_nan() } else { signature.result == BasicType::Double && f64::from_bits(v).is_nan() };
                let is_right = match end {
                    End::Return(expected) => !is_trapped && (value == expected || matches!((value, expected), (Some(x), Some(y)) if is_nan(x) && is_nan(y))),
                    _ => is_trapped,
                };
                assert!(is_right, "{class}.{name}{descriptor} of {stack:x?}: {value:x?}, trapped: {is_trapped}, instead of {end:x?}\n{}", optimized.dump());
            }
        }
    }
    println!("{parsed} methods, {runs} runs; refused: {refused:?}");
    assert!(parsed >= 40, "only {parsed} methods were parsed");
}
