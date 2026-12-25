//! C2, the server compiler: a port of HotSpot's share/opto (compile.cpp).

/// Whether there are these instructions. WebAssembly has something for all but those of AVX2, which the
/// stubs for arrays need.
#[cfg(target_family = "wasm")]
macro_rules! processor_has { ($name:tt) => { !matches!($name.as_bytes(), b"avx2") } }
#[cfg(target_arch = "x86_64")]
macro_rules! processor_has { ($name:tt) => { std::arch::is_x86_feature_detected!($name) } }

#[cfg(target_arch = "x86_64")]
mod arrays;
mod boxes;
#[cfg(target_arch = "x86_64")]
mod chaitin;
mod constants;
mod escape;
mod graph;
mod ideal;
mod inline;
mod intrinsics;
mod locks;
mod loops;
mod machine;
mod matcher;
mod memory;
mod merge_stores;
mod new_objects;
mod objects;
#[cfg(target_arch = "x86_64")]
mod output;
mod parse;
mod schedule;
mod superword;
mod switch;
#[cfg(test)]
mod tests;
mod types;
mod unroll;
#[cfg(target_family = "wasm")]
mod wasm_generator;

use super::ci::signature::Signature;
use super::code::nmethod::CompiledCode;
#[cfg(target_arch = "x86_64")]
use super::options::Options;
use super::runtime::{stubs::java_calling_convention, Environment};
use super::{Bailout, CompLevel, Compiler};
use crate::class_loader::methods::MethodInfo;

pub(crate) struct C2;

impl Compiler for C2 {
    fn compile(&self, method: &MethodInfo, _level: CompLevel, osr_bci: Option<usize>, env: &Environment) -> Result<CompiledCode, Bailout> {
        let parse::Parsed { mut graph, dependencies, mut objects } = parse::Parser::parse(method, &env.vm, osr_bci)?;
        // Compile::Optimize
        graph.remove_useless();
        graph.optimize()?;
        constants::fold_loads(&mut graph, &env.vm, &mut objects)?;
        boxes::eliminate_unboxing(&mut graph)?;
        // Loops that are gone can leave only constant indices.
        escape::eliminate_allocations(&mut graph)?;
        constants::fold_loads(&mut graph, &env.vm, &mut objects)?;
        loops::optimize(&mut graph, &env.vm)?;
        locks::coarsen(&mut graph);
        graph.optimize_changed()?;
        escape::eliminate_allocations(&mut graph)?;
        merge_stores::merge_stores(&mut graph);
        graph.optimize_changed()?;
        graph.verify();
        // Compile::Code_Gen
        let (params, _) = java_calling_convention(&Signature::of_code(method, osr_bci).params);
        let code = schedule::schedule(matcher::match_graph(&graph, &params)?)?;
        Ok(CompiledCode { dependencies, objects, ..generate(method, osr_bci, code, env)? })
    }
}

#[cfg(target_family = "wasm")]
fn generate(method: &MethodInfo, osr_bci: Option<usize>, code: machine::MachineCode, env: &Environment) -> Result<CompiledCode, Bailout> {
    wasm_generator::generate(method, osr_bci, &code, env)
}

/// PhaseChaitin and PhaseOutput
#[cfg(target_arch = "x86_64")]
fn generate(method: &MethodInfo, osr_bci: Option<usize>, mut code: machine::MachineCode, env: &Environment) -> Result<CompiledCode, Bailout> {
    let registers = chaitin::allocate_registers(&mut code)?;
    chaitin::leave_vectors(&mut code);
    if Options::get().print_lir { eprintln!("{}{}:\n{}", method.get_name(), method.get_descriptor(), code.describe(&registers)); }
    let compiled = output::output(method, osr_bci.is_some(), &code, &registers, env);
    if Options::get().print_assembly {
        let hex: String = compiled.code.iter().map(|b| format!("{b:02x}")).collect();
        eprintln!("Code of {}{}: {hex}", method.get_name(), method.get_descriptor());
    }
    Ok(compiled)
}
