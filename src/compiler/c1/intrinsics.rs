//! Calls that become instructions, or calls of C functions (GraphBuilder::
//! build_graph_for_intrinsic).

use super::graph_builder::GraphBuilder;
use super::ir::*;
use crate::class_loader::class_file::{ClassFile, STATIC_FIELD_OFFSET_BASE};
use crate::class_loader::methods::MethodInfo;
use crate::compiler::ci::intrinsics::{Intrinsic, UnsafeAccess};
use crate::compiler::ci::signature::{BasicType, Signature};
use crate::runtime::types::{ElemType};

impl GraphBuilder<'_> {
    /// Whether the call has been replaced.
    pub(super) fn try_intrinsic(&mut self, method: &MethodInfo, args: &[Value]) -> bool {
        let Some(intrinsic) = Intrinsic::of(method) else { return false };
        let convert = |op| Node::Convert { op, x: args[0] };
        let node = match intrinsic {
            Intrinsic::Unsafe(access) => return self.try_unsafe(access, args),
            Intrinsic::Fence { full } => {
                self.append_node(BasicType::Void, Node::NullCheck(args[0]));
                Node::Fence { full }
            }
            // C1 has none of HotSpot's either.
            // C2's, too: C1 inlines the methods.
            Intrinsic::AllocateInstance | Intrinsic::AllocateUninitializedArray | Intrinsic::ArraysEqual { .. } | Intrinsic::ArrayHash | Intrinsic::ArraySort | Intrinsic::ArrayPartition | Intrinsic::Bits { .. } | Intrinsic::ReverseBytes16 { .. } | Intrinsic::Abs(_)
            | Intrinsic::CheckIndex { .. } | Intrinsic::MinMax { .. } | Intrinsic::Round(_)
            | Intrinsic::ReferenceRefersTo | Intrinsic::ReferenceClear => return false,
            Intrinsic::ReferenceGet => {
                let Ok(field) = self.scope.pool.well_known_field("java/lang/ref/Reference", "referent") else { return false };
                // A collection can clear it, like another thread that stores to a volatile field.
                Node::LoadField { obj: args[0], field, volatile: true }
            }
            Intrinsic::IsInstance => return self.try_is_instance(args[0], args[1]),
            Intrinsic::GetChar | Intrinsic::PutChar => return self.char_access(intrinsic == Intrinsic::PutChar, args),
            Intrinsic::Sqrt => Node::Sqrt(args[0]),
            Intrinsic::Math(function) | Intrinsic::Time(function) => Node::CallLeaf { function, args: args.to_vec() },
            Intrinsic::FloatToBits => convert(Conversion::FloatToBits),
            Intrinsic::BitsToFloat => convert(Conversion::BitsToFloat),
            Intrinsic::DoubleToBits => convert(Conversion::DoubleToBits),
            Intrinsic::BitsToDouble => convert(Conversion::BitsToDouble),
            Intrinsic::ArrayCopy => Node::ArrayCopy { method, args: args.to_vec() },
            Intrinsic::GetClass => Node::GetClass(args[0]),
            Intrinsic::CurrentThread => Node::CurrentThread,
        };
        let ty = Signature::of(method).result;
        if ty == BasicType::Void { self.append_node(ty, node); } else { self.push(ty, node); }
        true
    }

    /// do_isInstance. For a constant class it is `instanceof`.
    fn try_is_instance(&mut self, class: Value, obj: Value) -> bool {
        let pool = &self.scope.pool;
        let constant = self.known_object(class).and_then(|c| pool.vm.mirror_klass(c)).map(|k| k as *const ClassFile);
        let node = match constant {
            Some(klass) => Node::InstanceOf { obj, klass },
            None => {
                let Ok(field) = pool.well_known_field("java/lang/Class", "klass") else { return false };
                let klass = self.append_node(BasicType::Long, Node::LoadField { obj: class, field, volatile: false });
                Node::IsInstance { klass, obj }
            }
        };
        self.push(BasicType::Int, node);
        true
    }

    /// append_unsafe_get, _put, _CAS and _get_and_set.
    fn try_unsafe(&mut self, access: UnsafeAccess, args: &[Value]) -> bool {
        use BasicType::{Int, Void};
        let (obj, offset) = (args[1], args[2]);
        // Unlike in HotSpot the static fields of a class aren't in its mirror.
        let check = match self.constant_of(offset) {
            Some(offset) if offset.as_integer().is_some_and(|o| o < STATIC_FIELD_OFFSET_BASE) => None,
            _ if self.constant_of(obj) == Some(Const::Null) => None,
            _ => match self.scope.pool.vm.loaded_class("java/lang/Class") {
                Some(class) if self.can_trap => Some(Node::NotStaticField { obj, offset, class }),
                _ => return false,
            },
        };
        self.append_node(Void, Node::NullCheck(args[0]));
        if let Some(node) = check { self.append_node(Void, node); }
        let ty = BasicType::of_element(access.elem());
        match access {
            UnsafeAccess::Get { elem: ElemType::Boolean, volatile } => {
                // It can be any byte.
                let x = self.append_node(Int, Node::UnsafeGet { obj, offset, elem: ElemType::Byte, volatile });
                let (zero, one) = (self.append_node(Int, Node::Const(Const::Int(0))), self.append_node(Int, Node::Const(Const::Int(1))));
                self.push(Int, Node::IfOp { cond: Cond::Ne, x, y: zero, then: one, otherwise: zero });
            }
            UnsafeAccess::Get { elem, volatile } => self.push(ty, Node::UnsafeGet { obj, offset, elem, volatile }),
            UnsafeAccess::Put { elem, volatile } => { self.append_node(Void, Node::UnsafePut { obj, offset, elem, value: args[3], volatile }); }
            UnsafeAccess::CompareAndSet(elem) => self.push(Int, Node::CompareAndSet { obj, offset, elem, expected: args[3], new: args[4] }),
            UnsafeAccess::GetAndUpdate(elem, update) => self.push(ty, Node::GetAndUpdate { obj, offset, elem, update, value: args[3] }),
        }
        true
    }

    /// append_char_access
    fn char_access(&mut self, is_store: bool, args: &[Value]) -> bool {
        use BasicType::{Int, Long, Void};
        let (obj, elem) = (args[0], ElemType::Char);
        self.append_node(Void, Node::NullCheck(obj));
        let index = self.append_node(Long, Node::Convert { op: Conversion::I2l, x: args[1] });
        let count = self.append_node(Int, Node::Const(Const::Int(elem.log2_size() as i32)));
        let bytes = self.append_node(Long, Node::Shift { op: ShiftOp::Shl, x: index, count });
        let base = self.append_node(Long, Node::Const(Const::Long(ElemType::Byte.base_offset() as i64)));
        let offset = self.append_node(Long, Node::Arith { op: ArithOp::Add, x: bytes, y: base });
        if is_store {
            self.append_node(Void, Node::UnsafePut { obj, offset, elem, value: args[2], volatile: false });
        } else {
            self.push(Int, Node::UnsafeGet { obj, offset, elem, volatile: false });
        }
        true
    }
}
