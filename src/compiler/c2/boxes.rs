//! What is in a box, without looking into it (LoadNode::eliminate_autobox, and what
//! split_through_phi does for boxes). The number in a box never changes, so it is known wherever
//! the box is: `valueOf` gives a new one with it, or one of a cache by its index there.

use super::escape::loaded;
use super::graph::*;
use super::loops::phis_of;
use super::memory::{BASE, OFFSET, VALUE};
use super::types::{Kind, Type};
use crate::class_loader::class_file::ClassFile;
use crate::compiler::ci::call_site::CallTarget;
use crate::compiler::code::nmethod::BoxCache;
use crate::compiler::Bailout;
use crate::runtime::types::ElemType;
use fxhash::FxHashMap as HashMap;

const NONE: NodeId = NodeId::NONE;

/// ciInstanceKlass::is_box_klass
pub(super) fn is_box(class: &ClassFile) -> bool {
    matches!(class.get_name(), "java/lang/Integer" | "java/lang/Long" | "java/lang/Boolean" | "java/lang/Character" | "java/lang/Byte"
        | "java/lang/Short" | "java/lang/Float" | "java/lang/Double")
}
/// ciField::initialize_from: the classes whose field `cache` is such an array.
pub(super) fn is_cache_holder(class: &ClassFile) -> bool {
    matches!(class.get_name(), "java/lang/Integer$IntegerCache" | "java/lang/Long$LongCache" | "java/lang/Character$CharacterCache"
        | "java/lang/Byte$ByteCache" | "java/lang/Short$ShortCache")
}

pub(super) fn eliminate_unboxing(g: &mut Graph) -> Result<(), Bailout> {
    let mut contents = Contents { known: HashMap::default() };
    let mut changed = false;
    for n in (0..g.nodes.len() as u32).map(NodeId) {
        let Op::Load(cell, alias) = g.op(n) else { continue };
        // SAFETY: classes stay as long as the VM.
        if !matches!(g.place(alias), Place::Field { class, .. } if is_box(unsafe { &*class })) { continue; }
        let object = g.uncast(g.input(n, BASE));
        if g.op(object) != Op::Phi && cache_of(g, object).is_none() && Contents::given(g, object).is_none() { continue; }
        let field = Field { alias, cell: match cell { Cell::UByte => Cell::Byte, cell => cell } };
        let Some(mut value) = contents.value(g, object, field) else { continue };
        if cell == Cell::UByte { let mask = g.int(0xff); value = g.math(Op::And(Kind::Int), Kind::Int, &[value, mask]); }
        g.replace(n, value);
        changed = true;
    }
    if changed { g.optimize_changed()?; }
    for n in (0..g.nodes.len() as u32).map(NodeId) {
        if g.op(n) == Op::Phi { only_for_interpreter(g, n); }
    }
    g.optimize_changed()
}

/// A box from `valueOf` that only states of the interpreter have is made when one is needed
/// (AutoBoxObjectValue).
fn only_for_interpreter(g: &mut Graph, phi: NodeId) {
    let boxes: Vec<_> = g.node(phi).ins[1..].iter().map(|&v| g.uncast(v)).collect();
    let Some(cache) = boxes.iter().find_map(|&b| cache_of(g, b)) else { return };
    // SAFETY: classes stay as long as the VM.
    let Some([field]) = unsafe { &*cache.class }.field_layout_if_built().map(|l| &l.entries[..]) else { return };
    let cell = Cell::of(field.field.ty());
    let field = Field { alias: g.alias(Place::Field { class: cache.class, offset: field.field.offset() as u32 }), cell };

    let (mut pointers, mut states, mut next) = (vec![phi], vec![], 0);
    while let Some(&p) = pointers.get(next) {
        next += 1;
        for &user in g.outs(p) {
            match g.op(user) {
                Op::Cast(_) => if !pointers.contains(&user) { pointers.push(user); },
                Op::Trap | Op::SafePoint | Op::Call => {
                    let is_value = |i: usize| g.node(user).activations().iter().any(|a| a.locals.contains(&i) || a.stack.contains(&i));
                    if !(0..g.node(user).ins.len()).all(|i| g.input(user, i) != p || is_value(i)) { return; }
                    if !states.contains(&user) { states.push(user); }
                }
                _ => return,
            }
        }
    }
    if states.is_empty() { return; }
    // Either way there is the same number in it, as `valueOf` does it.
    let mut value = NONE;
    for &b in &boxes {
        let known = match cache_of(g, b) {
            Some(of) if of == cache => Contents::index(g, b, cache, cell.kind()),
            Some(_) => return,
            None => { let Some(v) = Contents::stored(g, b, field) else { return }; v }
        };
        let known = g.uncast(known);
        if value != NONE && value != known { return; }
        value = known;
    }
    let ty = g.ty(phi);
    for n in states {
        let object = g.add(Op::ScalarObject, &[NONE, value], ty);
        g.nodes[object.idx()].extra = Extra::Object(Box::new(ScalarObject { class: cache.class, length: None, fields: vec![0], cache: Some(cache) }));
        for i in 0..g.node(n).ins.len() { if pointers.contains(&g.input(n, i)) { g.set_input(n, i, object); } }
        g.enqueue(n);
    }
    for p in pointers { g.enqueue(p); }
}

/// The cache that `object` is loaded from.
fn cache_of(g: &Graph, object: NodeId) -> Option<BoxCache> {
    if !matches!(g.op(object), Op::Load(Cell::Narrow, _)) { return None; }
    let array = g.ty(g.input(object, BASE)).as_reference()?.constant()?;
    g.box_caches.iter().copied().find(|c| c.array == array)
}

#[derive(Copy, Clone)]
struct Field { alias: Alias, cell: Cell }

/// By phi of boxes: that of what is in them. None: it isn't known of all.
struct Contents { known: HashMap<NodeId, Option<NodeId>> }

impl Contents {
    fn value(&mut self, g: &mut Graph, object: NodeId, field: Field) -> Option<NodeId> {
        if !self.is_known(g, object, field) { return None; }
        Some(self.make(g, object, field))
    }
    /// Whether all boxes that `object` can be are new, or of a cache.
    fn is_known(&self, g: &Graph, object: NodeId, field: Field) -> bool {
        let (mut seen, mut next) = (vec![object], 0);
        while let Some(&n) = seen.get(next) {
            next += 1;
            if g.op(n) == Op::Phi {
                for i in 1..g.node(n).ins.len() {
                    let v = g.uncast(g.input(n, i));
                    if g.ty(v) != Type::Top && !seen.contains(&v) { seen.push(v); }
                }
            } else if cache_of(g, n).is_none() && Self::stored(g, n, field).or_else(|| Self::given(g, n)).is_none() { return false; }
        }
        true
    }
    /// What the constructor has stored in a new box.
    fn stored(g: &Graph, object: NodeId, field: Field) -> Option<NodeId> {
        if g.op(object) != Op::Proj(Out::Value) { return None; }
        let Extra::Call(data) = &g.node(g.input(object, 0)).extra else { return None };
        if !matches!(data.callee, Callee::NewInstance(_)) { return None; }
        let mut stores = g.outs(object).iter().copied().filter(|&o| matches!(g.op(o), Op::Store(_, alias) if alias == field.alias) && g.input(o, BASE) == object);
        let store = stores.next()?;
        stores.next().is_none().then(|| g.input(store, VALUE))
    }
    /// MemNode::can_see_stored_value: what a call of `valueOf` that isn't inlined got.
    fn given(g: &Graph, object: NodeId) -> Option<NodeId> {
        if g.op(object) != Op::Proj(Out::Value) { return None; }
        let call = g.input(object, 0);
        let Extra::Call(data) = &g.node(call).extra else { return None };
        let Callee::Java(CallTarget::Method(method)) = data.callee else { return None };
        // SAFETY: methods and classes stay as long as the VM.
        let (method, holder) = unsafe { (&*method, (*method).holder().as_ref()?) };
        // is_boxing_method
        let is_boxing = is_box(holder) && method.get_name() == "valueOf" && !method.get_descriptor().starts_with("(Ljava");
        is_boxing.then(|| g.input(call, data.args.start))
    }
    fn make(&mut self, g: &mut Graph, object: NodeId, field: Field) -> NodeId {
        if let Some(&Some(known)) = self.known.get(&object) { return known; }
        let kind = field.cell.kind();
        if g.op(object) == Op::Phi {
            let region = g.input(object, 0);
            debug_assert!(phis_of(g, region).contains(&object));
            let phi = g.add(Op::Phi, &[region], Type::any(kind));
            self.known.insert(object, Some(phi));
            for i in 1..g.node(object).ins.len() {
                let v = g.uncast(g.input(object, i));
                let v = if g.ty(v) == Type::Top { g.top } else { self.make(g, v, field) };
                g.add_input(phi, v);
            }
            g.enqueue(phi);
            return phi;
        }
        let value = match cache_of(g, object) {
            Some(cache) => Self::index(g, object, cache, kind),
            None => { let v = Self::stored(g, object, field).or_else(|| Self::given(g, object)).expect("a new box"); loaded(g, v, field.cell) }
        };
        self.known.insert(object, Some(value));
        value
    }
    /// The number that belongs to the index of an element. There is a range check, so nothing
    /// overflows.
    fn index(g: &mut Graph, element: NodeId, cache: BoxCache, kind: Kind) -> NodeId {
        let (long, shift) = (Kind::Long, Cell::Narrow.log2_size() as i64);
        let (scaled, constant) = g.split_offset(g.input(element, OFFSET));
        let first = ((constant - ElemType::Ref.base_offset() as i64) >> shift) + cache.low;
        let first = g.integer(long, first);
        let value = if scaled == NONE { first } else {
            let index = if g.op(scaled) == Op::Shl(long) && g.constant(g.input(scaled, 2)) == Some(shift) { g.input(scaled, 1) } else {
                let by = g.int(shift as i32);
                g.math(Op::Shr(long), long, &[scaled, by])
            };
            g.math(Op::Add(long), long, &[index, first])
        };
        if kind == long { value } else { g.math(Op::Convert(long, Kind::Int), Kind::Int, &[value]) }
    }
}
