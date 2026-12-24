//! C2, the server compiler: a port of HotSpot's share/opto (compile.cpp).

mod arrays;
mod boxes;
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
mod output;
mod parse;
mod schedule;
mod superword;
mod switch;
#[cfg(test)]
mod tests;
mod types;
mod unroll;

use super::ci::signature::Signature;
use super::code::nmethod::CompiledCode;
use super::options::Options;
use super::runtime::{adapters::java_calling_convention, Environment};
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
        let mut code = schedule::schedule(matcher::match_graph(&graph, &params)?)?;
        let registers = chaitin::allocate_registers(&mut code)?;
        chaitin::leave_vectors(&mut code);
        if Options::get().print_lir { eprintln!("{}{}:\n{}", method.get_name(), method.get_descriptor(), code.describe(&registers)); }
        let compiled = output::output(method, osr_bci.is_some(), &code, &registers, env);
        if Options::get().print_assembly {
            let hex: String = compiled.code.iter().map(|b| format!("{b:02x}")).collect();
            eprintln!("Code of {}{}: {hex}", method.get_name(), method.get_descriptor());
        }
        Ok(CompiledCode { dependencies, objects, ..compiled })
    }
}
