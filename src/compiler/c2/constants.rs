//! Loads that always give the same, from objects that became known after the load was made
//! (LoadNode::Value, "optimize loads from constant fields" and "from stable arrays").

use super::graph::{Cell, Graph, NodeId, Op, Place};
use super::memory::{BASE, OFFSET};
use super::objects::type_of_known;
use crate::compiler::ci::objects::{FieldValue, ObjectConstant};
use crate::compiler::ci::Ci;
use crate::compiler::Bailout;
use crate::runtime::types::array_base_offset;

/// The objects found this way join `objects`, which keeps them.
pub(super) fn fold_loads(g: &mut Graph, vm: &Ci, objects: &mut Vec<ObjectConstant>) -> Result<(), Bailout> {
    // What was loaded can be the object of another load.
    loop {
        let mut changed = false;
        for n in (0..g.nodes.len() as u32).map(NodeId) {
            let Some((value, dimensions, cell)) = constant_load(g, vm, n) else { continue };
            if let FieldValue::Object(object) = &value {
                if dimensions > 0 { g.stable_arrays.push((object.address(), dimensions)); }
                objects.push(object.clone());
            }
            let known = g.con(type_of_known(vm, &value, cell));
            g.replace(n, known);
            changed = true;
        }
        if !changed { return Ok(()); }
        g.optimize_changed()?;
    }
}

fn constant_load(g: &Graph, vm: &Ci, n: NodeId) -> Option<(FieldValue, usize, Cell)> {
    let Op::Load(cell, alias) = g.op(n) else { return None };
    let object = g.ty(g.uncast(g.input(n, BASE))).as_object()?;
    let (class, offset) = match g.place(alias) {
        Place::Field { class, offset } => (class, offset),
        Place::Elements(_) => return stable_element(g, vm, n, cell, object),
        _ => return None,
    };
    if g.constant(g.input(n, OFFSET)) != Some(offset as i64) { return None; }
    // SAFETY: classes stay as long as the VM.
    let holder = unsafe { &*class };
    let entry = holder.field_layout_if_built()?.entries.iter().find(|e| e.field.offset() as u32 == offset && *e.declaring_class == *holder.get_name())?;
    if Cell::of(entry.field.ty()) != cell { return None; }
    let (value, dimensions) = vm.constant_field(holder, entry, object)?;
    Some((value, dimensions, cell))
}

fn stable_element(g: &Graph, vm: &Ci, n: NodeId, cell: Cell, array: usize) -> Option<(FieldValue, usize, Cell)> {
    let &(_, dimensions) = g.stable_arrays.iter().find(|a| a.0 == array)?;
    let offset = usize::try_from(g.constant(g.input(n, OFFSET))?).ok()?.checked_sub(array_base_offset(cell.log2_size() as usize))?;
    let (index, rest) = (offset >> cell.log2_size(), offset & ((1 << cell.log2_size()) - 1));
    if rest != 0 || Cell::of(vm.array_element_type(array)?) != cell { return None; }
    let value = vm.array_element(array, index).filter(|v| !v.is_default())?;
    Some((value, dimensions - 1, cell))
}
