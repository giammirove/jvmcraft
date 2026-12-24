#![allow(dead_code)]

use color_eyre::eyre::{eyre, Result};
use log::debug;

use crate::class_loader::attributes::Code;
use crate::class_loader::class_file::ClassFile;
use crate::class_loader::constant_pool::ConstantPool;
use crate::class_loader::methods::MethodInfo;
use crate::runtime::heap::Heap;
use crate::utils::ju4;

const ALOAD_0: u8 = 0x2a;
const ALOAD_1: u8 = 0x2b;
const ALOAD_2: u8 = 0x2c;
const ALOAD_3: u8 = 0x2d;
const ALOAD: u8 = 0x19;
const ASTORE_0: u8 = 0x4b;
const ASTORE_1: u8 = 0x4c;
const ASTORE_2: u8 = 0x4d;
const ASTORE_3: u8 = 0x4e;
const ASTORE: u8 = 0x3a;
const ILOAD_0: u8 = 0x1a;
const ILOAD_1: u8 = 0x1b;
const ILOAD_2: u8 = 0x1c;
const ILOAD_3: u8 = 0x1d;
const ILOAD: u8 = 0x15;
const LLOAD_0: u8 = 0x1e;
const LLOAD_1: u8 = 0x1f;
const LLOAD_2: u8 = 0x20;
const LLOAD_3: u8 = 0x21;
const LLOAD: u8 = 0x16;
const FLOAD_0: u8 = 0x22;
const FLOAD_1: u8 = 0x23;
const FLOAD_2: u8 = 0x24;
const FLOAD_3: u8 = 0x25;
const FLOAD: u8 = 0x17;
const DLOAD_0: u8 = 0x26;
const DLOAD_1: u8 = 0x27;
const DLOAD_2: u8 = 0x28;
const DLOAD_3: u8 = 0x29;
const DLOAD: u8 = 0x18;
const ISTORE: u8 = 0x36;
const LSTORE: u8 = 0x37;
const FSTORE: u8 = 0x38;
const DSTORE: u8 = 0x39;
const INVOKESTATIC: u8 = 0xb8;
const INVOKEVIRTUAL: u8 = 0xb6;
const INVOKESPECIAL: u8 = 0xb7;
const INVOKEINTERFACE: u8 = 0xb9;
const ARETURN: u8 = 0xb0;
const IRETURN: u8 = 0xac;
const LRETURN: u8 = 0xad;
const FRETURN: u8 = 0xae;
const DRETURN: u8 = 0xaf;
const RETURN: u8 = 0xb1;
const GETSTATIC: u8 = 0xb2;
const PUTSTATIC: u8 = 0xb3;
const GETFIELD: u8 = 0xb4;
const PUTFIELD: u8 = 0xb5;
const CHECKCAST: u8 = 0xc0;
const ACONST_NULL: u8 = 0x01;
const ICONST_M1: u8 = 0x02;
const ICONST_0: u8 = 0x03;
const ICONST_1: u8 = 0x04;
const ICONST_2: u8 = 0x05;
const ICONST_3: u8 = 0x06;
const ICONST_4: u8 = 0x07;
const ICONST_5: u8 = 0x08;
const BIPUSH: u8 = 0x10;
const SIPUSH: u8 = 0x11;
const LDC: u8 = 0x12;
const LDC_W: u8 = 0x13;

const MN_IS_FIELD: i32 = 0x00040000;
const MN_REFERENCE_KIND_SHIFT: i32 = 24;
const MN_REFERENCE_KIND_MASK: i32 = 0xF;
const REF_GET_FIELD: i32 = 1;
const REF_GET_STATIC: i32 = 2;
const REF_PUT_FIELD: i32 = 3;
const REF_PUT_STATIC: i32 = 4;
const REF_INVOKE_VIRTUAL: i32 = 5;
const REF_INVOKE_STATIC: i32 = 6;
const REF_INVOKE_SPECIAL: i32 = 7;
const REF_INVOKE_INTERFACE: i32 = 9;

pub fn compile_lambda_form(heap: &Heap, lambdaform_ref: ju4, class_name: &str) -> Result<ClassFile> {
    let lf_obj = heap.get_obj_view(lambdaform_ref)?;

    let names_ref = lf_obj.get_field("names")?.as_ref();
    let arity = lf_obj.get_field("arity")?.as_int();
    let result_idx = lf_obj.get_field("result")?.as_int();

    let names_arr = heap.get_array_view(names_ref)?;
    let names_len = names_arr.len();

    debug!(
        "compile_lambda_form: class={} arity={} result={} names_len={}",
        class_name, arity, result_idx, names_len
    );

    // Build localsMap: each Name gets one local slot (all erased to Object)
    let mut locals_map: Vec<u16> = Vec::with_capacity(names_len);
    let mut next_local: u16 = 0;
    for _ in 0..names_len {
        locals_map.push(next_local);
        next_local += 1;
    }

    let mut class_file = ClassFile::create_array(class_name.to_string())?;
    class_file.set_name(class_name.to_string());

    let mut bytecode: Vec<u8> = Vec::new();

    // Emit body for names[arity..]
    for name_idx in (arity as usize)..names_len {
        let name_ref = names_arr.get(name_idx)?.as_ref();
        if name_ref == 0 {
            continue;
        }
        let name_obj = heap.get_obj_view(name_ref)?;

        let function_ref = name_obj.get_field("function")?.as_ref();
        if function_ref == 0 {
            return Err(eyre!("LambdaForm Name[{}] has null function", name_idx));
        }
        let function_obj = heap.get_obj_view(function_ref)?;

        let member_ref = function_obj.get_field("member")?.as_ref();
        if member_ref == 0 {
            return Err(eyre!("LambdaForm Name[{}] function has null member", name_idx));
        }
        let member_obj = heap.get_obj_view(member_ref)?;

        let clazz_ref = member_obj.get_field("clazz")?.as_ref();
        let member_class = if clazz_ref != 0 {
            heap.get_classname_from_class_obj(clazz_ref)?
        } else {
            "java/lang/Object".to_string()
        };

        let member_name_ref = member_obj.get_field("name")?.as_ref();
        let member_name = if member_name_ref != 0 {
            heap.get_string(member_name_ref)?
        } else {
            String::new()
        };

        let flags = member_obj.get_field("flags")?.as_int();
        let ref_kind = (flags >> MN_REFERENCE_KIND_SHIFT) & MN_REFERENCE_KIND_MASK;
        let is_field = (flags & MN_IS_FIELD) != 0;

        // Read method/field type descriptor from member
        let type_ref = member_obj.get_field("type")?.as_ref();
        let member_descriptor = resolve_member_descriptor(heap, type_ref, is_field, &member_name)?;

        // Emit argument loads
        let arguments_ref = name_obj.get_field("arguments")?.as_ref();
        let arg_count = if arguments_ref != 0 {
            let args_arr = heap.get_array_view(arguments_ref)?;
            let args_len = args_arr.len();

            for arg_i in 0..args_len {
                let arg_slot = args_arr.get(arg_i)?;
                let arg_ref = arg_slot.as_ref();

                if arg_ref == 0 {
                    bytecode.push(ACONST_NULL);
                } else if let Ok(arg_obj) = heap.get_obj_view(arg_ref) {
                    let arg_classname = arg_obj.get_classname();
                    if arg_classname == "java/lang/invoke/LambdaForm$Name" {
                        let arg_index = arg_obj.get_field("index")?.as_int() as usize;
                        emit_aload(&mut bytecode, locals_map[arg_index]);
                    } else {
                        // Object constant: store ref as integer CP entry
                        emit_constant_ref(&mut bytecode, class_file.get_constant_pool_mut(), arg_ref);
                    }
                } else {
                    // Raw int value
                    emit_int_constant(&mut bytecode, class_file.get_constant_pool_mut(), arg_slot.as_int());
                }
            }
            args_len
        } else {
            0
        };

        if is_field {
            emit_field_access(
                &mut bytecode,
                class_file.get_constant_pool_mut(),
                &member_class,
                &member_name,
                &member_descriptor,
                ref_kind,
            );
        } else {
            emit_invoke(
                &mut bytecode,
                class_file.get_constant_pool_mut(),
                &member_class,
                &member_name,
                &member_descriptor,
                ref_kind,
                arg_count,
            );
        }

        // Store result in local if this isn't the final result
        let is_last = name_idx == (result_idx as usize);
        if !is_last {
            emit_astore(&mut bytecode, locals_map[name_idx]);
        }
    }

    // If the last emitted Name wasn't the result, load result and return
    let last_emitted = names_len - 1;
    if last_emitted != result_idx as usize {
        if result_idx < 0 {
            bytecode.push(RETURN);
        } else {
            emit_aload(&mut bytecode, locals_map[result_idx as usize]);
            bytecode.push(ARETURN);
        }
    } else {
        bytecode.push(ARETURN);
    }

    // Build method descriptor: (Object*arity)Object
    let descriptor = build_erased_descriptor(arity as usize, result_idx >= 0);

    let max_stack = 20u16; // conservative
    let max_locals = next_local;
    let code = Code::synthetic(max_stack, max_locals, bytecode);
    let method = MethodInfo::synthetic("invoke", &descriptor, code);
    class_file.add_method(method);

    Ok(class_file)
}

fn resolve_member_descriptor(heap: &Heap, type_ref: ju4, is_field: bool, _member_name: &str) -> Result<String> {
    if type_ref == 0 {
        if is_field {
            return Ok("Ljava/lang/Object;".to_string());
        }
        return Ok("()Ljava/lang/Object;".to_string());
    }

    let type_obj = heap.get_obj_view(type_ref)?;
    let type_classname = type_obj.get_classname();

    if type_classname == "java/lang/invoke/MethodType" {
        // Build descriptor from MethodType object
        let rtype_ref = type_obj.get_field("rtype")?.as_ref();
        let ptypes_ref = type_obj.get_field("ptypes")?.as_ref();

        let mut desc = String::from("(");
        if ptypes_ref != 0 {
            let ptypes_arr = heap.get_array_view(ptypes_ref)?;
            for i in 0..ptypes_arr.len() {
                let ptype_ref = ptypes_arr.get(i)?.as_ref();
                if ptype_ref != 0 {
                    let ptype_name = heap.get_classname_from_class_obj(ptype_ref)?;
                    desc.push_str(&class_to_field_descriptor(&ptype_name));
                } else {
                    desc.push_str("Ljava/lang/Object;");
                }
            }
        }
        desc.push(')');

        if rtype_ref != 0 {
            let rtype_name = heap.get_classname_from_class_obj(rtype_ref)?;
            desc.push_str(&class_to_field_descriptor(&rtype_name));
        } else {
            desc.push('V');
        }

        Ok(desc)
    } else if type_classname == "java/lang/Class" {
        // Field type: just the field descriptor
        let field_type = heap.get_classname_from_class_obj(type_ref)?;
        Ok(class_to_field_descriptor(&field_type))
    } else {
        // Fallback: erased
        if is_field {
            Ok("Ljava/lang/Object;".to_string())
        } else {
            Ok("()Ljava/lang/Object;".to_string())
        }
    }
}

fn class_to_field_descriptor(class_name: &str) -> String {
    match class_name {
        "I" | "int" => "I".to_string(),
        "J" | "long" => "J".to_string(),
        "F" | "float" => "F".to_string(),
        "D" | "double" => "D".to_string(),
        "Z" | "boolean" => "Z".to_string(),
        "B" | "byte" => "B".to_string(),
        "C" | "char" => "C".to_string(),
        "S" | "short" => "S".to_string(),
        "V" | "void" => "V".to_string(),
        s if s.starts_with('[') => s.to_string(),
        s => format!("L{};", s),
    }
}

fn build_erased_descriptor(arity: usize, has_return: bool) -> String {
    let mut desc = String::from("(");
    for _ in 0..arity {
        desc.push_str("Ljava/lang/Object;");
    }
    desc.push(')');
    if has_return {
        desc.push_str("Ljava/lang/Object;");
    } else {
        desc.push('V');
    }
    desc
}

fn emit_aload(bytecode: &mut Vec<u8>, slot: u16) {
    match slot {
        0 => bytecode.push(ALOAD_0),
        1 => bytecode.push(ALOAD_1),
        2 => bytecode.push(ALOAD_2),
        3 => bytecode.push(ALOAD_3),
        _ => {
            bytecode.push(ALOAD);
            bytecode.push(slot as u8);
        }
    }
}

fn emit_astore(bytecode: &mut Vec<u8>, slot: u16) {
    match slot {
        0 => bytecode.push(ASTORE_0),
        1 => bytecode.push(ASTORE_1),
        2 => bytecode.push(ASTORE_2),
        3 => bytecode.push(ASTORE_3),
        _ => {
            bytecode.push(ASTORE);
            bytecode.push(slot as u8);
        }
    }
}

fn emit_int_constant(bytecode: &mut Vec<u8>, cp: &mut ConstantPool, value: i32) {
    match value {
        -1 => bytecode.push(ICONST_M1),
        0 => bytecode.push(ICONST_0),
        1 => bytecode.push(ICONST_1),
        2 => bytecode.push(ICONST_2),
        3 => bytecode.push(ICONST_3),
        4 => bytecode.push(ICONST_4),
        5 => bytecode.push(ICONST_5),
        v if (-128..=127).contains(&v) => {
            bytecode.push(BIPUSH);
            bytecode.push(v as u8);
        }
        v if (-32768..=32767).contains(&v) => {
            bytecode.push(SIPUSH);
            bytecode.push((v >> 8) as u8);
            bytecode.push(v as u8);
        }
        v => {
            let idx = add_integer_constant(cp, v);
            emit_ldc(bytecode, idx);
        }
    }
}

fn emit_constant_ref(bytecode: &mut Vec<u8>, cp: &mut ConstantPool, obj_ref: ju4) {
    let idx = add_integer_constant(cp, obj_ref as i32);
    emit_ldc(bytecode, idx);
}

fn emit_ldc(bytecode: &mut Vec<u8>, cp_index: u16) {
    if cp_index <= 255 {
        bytecode.push(LDC);
        bytecode.push(cp_index as u8);
    } else {
        bytecode.push(LDC_W);
        bytecode.push((cp_index >> 8) as u8);
        bytecode.push(cp_index as u8);
    }
}

fn add_integer_constant(cp: &mut ConstantPool, value: i32) -> u16 {
    cp.add_integer(value)
}

fn emit_field_access(
    bytecode: &mut Vec<u8>,
    cp: &mut ConstantPool,
    class_name: &str,
    field_name: &str,
    field_descriptor: &str,
    ref_kind: i32,
) {
    let idx = cp.add_fieldref(class_name, field_name, field_descriptor);
    let opcode = match ref_kind {
        REF_GET_FIELD => GETFIELD,
        REF_GET_STATIC => GETSTATIC,
        REF_PUT_FIELD => PUTFIELD,
        REF_PUT_STATIC => PUTSTATIC,
        _ => GETFIELD,
    };
    bytecode.push(opcode);
    bytecode.push((idx >> 8) as u8);
    bytecode.push(idx as u8);
}

fn emit_invoke(
    bytecode: &mut Vec<u8>,
    cp: &mut ConstantPool,
    class_name: &str,
    method_name: &str,
    descriptor: &str,
    ref_kind: i32,
    arg_count: usize,
) {
    let idx = if ref_kind == REF_INVOKE_INTERFACE {
        cp.add_interfaceref(class_name, method_name, descriptor)
    } else {
        cp.add_methodref(class_name, method_name, descriptor)
    };

    match ref_kind {
        REF_INVOKE_STATIC => {
            bytecode.push(INVOKESTATIC);
            bytecode.push((idx >> 8) as u8);
            bytecode.push(idx as u8);
        }
        REF_INVOKE_VIRTUAL => {
            bytecode.push(INVOKEVIRTUAL);
            bytecode.push((idx >> 8) as u8);
            bytecode.push(idx as u8);
        }
        REF_INVOKE_SPECIAL => {
            bytecode.push(INVOKESPECIAL);
            bytecode.push((idx >> 8) as u8);
            bytecode.push(idx as u8);
        }
        REF_INVOKE_INTERFACE => {
            // count = nargs + 1 (for receiver) but since all erased to Object, each arg is 1 slot
            let count = (arg_count as u8) + 1;
            bytecode.push(INVOKEINTERFACE);
            bytecode.push((idx >> 8) as u8);
            bytecode.push(idx as u8);
            bytecode.push(count);
            bytecode.push(0);
        }
        _ => {
            // Default to invokevirtual
            bytecode.push(INVOKEVIRTUAL);
            bytecode.push((idx >> 8) as u8);
            bytecode.push(idx as u8);
        }
    }
}
