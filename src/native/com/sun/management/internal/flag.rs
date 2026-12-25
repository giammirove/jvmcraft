//! com.sun.management.internal.Flag (Flag.c, and jmm_GetVMGlobals and jmm_SetVMGlobal in services/management.cpp)

use color_eyre::eyre::Result;

use crate::native::native_args::NativeFn;
use crate::runtime::arguments::{final_flags, is_given, FlagValue, Flags};
use crate::runtime::jvm::{vm, vm_mut, JavaThread};
use crate::runtime::types::{ElemType, Slot};

const FLAG: &str = "com/sun/management/internal/Flag";
const ORIGIN: &str = "com/sun/management/VMOption$Origin";

impl JavaThread {
    pub(super) fn lookup_flag(name: &str) -> Option<NativeFn> {
        Some(match name {
            // It looks up the constants of Origin, which `new_flag` does.
            "initialize" => |jt, _, _, _, _| jt.init_class(ORIGIN).map(|_| Slot::NONE),
            "getInternalFlagCount" => |_, _, _, _, _| Ok(Slot::int(Flags::NAMES.len() as i32)),
            "getAllFlagNames" => |jt, _, _, _, _| jt.string_array(&Flags::NAMES.iter().map(|name| name.to_string()).collect::<Vec<_>>()),
            "getFlags" => |jt, args, _, _, _| {
                let (names, count) = (args.params[0].as_ref(), args.params[2].as_int());
                if args.params[1].as_ref() == 0 { return Err(jt.alloc_exception("java/lang/NullPointerException").into()); }
                if count <= 0 { return Err(jt.alloc_exception("java/lang/IllegalArgumentException").into()); }
                let names: Vec<String> = if names == 0 { Flags::NAMES.iter().map(|name| name.to_string()).collect() } else {
                    let array = vm!(jt, heap).get_array_view(names)?;
                    let mut given = vec![];
                    for i in 0..array.len() {
                        let name = array.get(i)?.as_ref();
                        if name == 0 { return Err(jt.alloc_exception("java/lang/NullPointerException").into()); }
                        given.push(vm!(jt, heap).get_string(name)?);
                    }
                    given
                };
                jt.make_flags(&names[..names.len().min(count as usize)], args.params[1])
            },
            "setLongValue" | "setDoubleValue" | "setBooleanValue" | "setStringValue" => |jt, args, _, _, _| {
                let name = args.params[0].as_ref();
                if name == 0 { return Err(jt.throw_exception_msg("java/lang/NullPointerException", "The flag name cannot be null.").into()); }
                let name = vm!(jt, heap).get_string(name)?;
                // WriteableFlags::set_flag. None of ours can change while the program runs.
                let message = if Flags::NAMES.contains(&&*name) { "only 'writeable' flags can be set".to_owned() } else { format!("flag {name} does not exist") };
                Err(jt.throw_exception_msg("java/lang/IllegalArgumentException", &message).into())
            },
            _ => return None,
        })
    }

    fn make_flags(&mut self, names: &[String], array: Slot) -> Result<Slot> {
        let array = self.gc_root(array.as_ref());
        let flags = final_flags();
        let mut count = 0;
        for name in names {
            let Some(value) = flags.get(name) else { continue };
            let flag = self.new_flag(name, value)?;
            vm!(self, heap).get_array_view(array.get())?.set(count, flag)?;
            count += 1;
        }
        Ok(Slot::int(count as i32))
    }

    /// add_global_entry, and the object for it
    fn new_flag(&mut self, name: &str, value: FlagValue) -> Result<Slot> {
        let value = match value {
            FlagValue::Bool(value) => self.box_value(Slot::int(value as i32), ElemType::Boolean)?,
            FlagValue::Int(value) => self.box_long(value.into())?,
            FlagValue::Intx(value) => self.box_long(value.into())?,
            FlagValue::Size(value) => self.box_long(value as i64)?,
            FlagValue::Double(value) => self.box_double(value)?,
            FlagValue::Text(None) => Slot::NULL,
            FlagValue::Text(Some(_)) | FlagValue::List(_) => Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), &value.to_string())?),
        };
        let value = self.gc_root(value.as_ref());
        let origin = if is_given(name) { "VM_CREATION" } else { "DEFAULT" };
        let flag = self.new_instance(FLAG)?;
        let flag = self.gc_root(flag);
        let name = vm!(self, heap).alloc_string(vm_mut!(self, class_loader), name)?;
        let origin = vm!(self, class_loader).get(ORIGIN)?.get_static_field(origin)?;
        self.call_and_resolve_method(FLAG, "<init>", "(Ljava/lang/String;Ljava/lang/Object;ZZLcom/sun/management/VMOption$Origin;)V",
            &[Slot::obj_ref(flag.get()), Slot::obj_ref(name), Slot::obj_ref(value.get()), Slot::int(0), Slot::int(0), *origin])?;
        self.check_pending()?;
        Ok(Slot::obj_ref(flag.get()))
    }
}
