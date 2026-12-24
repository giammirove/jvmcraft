//! C1, the client compiler: a port of HotSpot's share/c1 (c1_Compilation).

mod block_order;
mod canonicalizer;
#[cfg(target_arch = "x86_64")]
mod control_flow;
mod dominators;
mod graph_builder;
mod intrinsics;
mod ir;
#[cfg(target_arch = "x86_64")]
mod linear_scan;
#[cfg(target_arch = "x86_64")]
mod lir;
#[cfg(target_arch = "x86_64")]
mod lir_assembler;
#[cfg(target_arch = "x86_64")]
mod lir_generator;
mod method_scope;
mod null_checks;
mod optimizer;
mod range_checks;
mod value_numbering;
#[cfg(target_family = "wasm")]
mod wasm_generator;
#[cfg(target_family = "wasm")]
mod wasm_liveness;

use super::ci::signature::Signature;
use super::code::nmethod::CompiledCode;
use super::options::Options;
use super::runtime::Environment;
use super::{Bailout, CompLevel, Compiler};
use crate::class_loader::methods::MethodInfo;

pub(crate) struct C1;

impl Compiler for C1 {
    fn compile(&self, method: &MethodInfo, level: CompLevel, osr_bci: Option<usize>, env: &Environment) -> Result<CompiledCode, Bailout> {
        let signature = Signature::of(method);
        let mut ir = graph_builder::GraphBuilder::build(method, &signature, &env.vm, level, osr_bci)?;
        let optimize = Options::get().optimize;
        // That would take away branches that are to be counted.
        if optimize && level != CompLevel::FullProfile { optimizer::optimize_blocks(&mut ir); }
        ir.split_critical_edges();
        if level.is_profiling() { graph_builder::count_loops(&mut ir, level); }
        let order = block_order::BlockOrder::compute(&ir);
        if optimize {
            let dominators = dominators::Dominators::compute(&ir, &order);
            let is_optimistic = !level.is_profiling() && method.compilation.is_optimistic();
            value_numbering::number_values(&mut ir, &order, &dominators, is_optimistic);
            range_checks::eliminate_range_checks(&mut ir, &dominators, is_optimistic);
            null_checks::eliminate_null_checks(&mut ir, !method.is_static() && osr_bci.is_none());
        }
        generate(method, osr_bci, ir, &order, env)
    }
}

#[cfg(target_family = "wasm")]
use wasm_generator::generate;

/// The code, by way of the LIR.
#[cfg(target_arch = "x86_64")]
fn generate(method: &MethodInfo, osr_bci: Option<usize>, ir: ir::Ir, order: &block_order::BlockOrder, env: &Environment) -> Result<CompiledCode, Bailout> {
    use super::ci::objects::ObjectConstant;
    let (params, _) = super::runtime::stubs::java_calling_convention(&Signature::of_code(method, osr_bci).params);
    let mut lir = lir_generator::LirGenerator::generate(&ir, order, &params);
    let print = |when: &str, lir: &lir::Lir, blocks: &[ir::BlockId]| if Options::get().print_lir {
        eprintln!("{when}: {}{}", method.get_name(), method.get_descriptor());
        for op in blocks.iter().flat_map(|b| &lir.blocks[b.idx()]) { eprintln!("  {op:?}"); }
    };
    print("LIR before register allocation", &lir, &order.order);
    let slots = linear_scan::allocate_registers(&ir, order, &mut lir)?;
    let blocks = control_flow::optimize(&ir, order, &mut lir);
    print("LIR", &lir, &blocks);
    let mut compiled = lir_assembler::assemble(osr_bci.is_none().then_some(method), &lir, &blocks, slots, ir.lock_count(), env);
    compiled.dependencies = ir.dependencies;
    let is_used = |o: &ObjectConstant| blocks.iter().flat_map(|b| &lir.blocks[b.idx()])
        .any(|op| matches!(op, lir::LirOp::LoadAbsolute { address, .. } if *address == o.address()));
    compiled.objects = ir.objects.into_iter().filter(is_used).collect();
    if Options::get().print_assembly {
        let hex: String = compiled.code.iter().map(|b| format!("{b:02x}")).collect();
        eprintln!("Code of {}{}: {hex}", method.get_name(), method.get_descriptor());
    }
    Ok(compiled)
}
