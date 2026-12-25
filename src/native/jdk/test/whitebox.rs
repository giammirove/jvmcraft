//! jdk.test.whitebox.WhiteBox, HotSpot's interface for tests of the VM (whitebox.cpp), with -XX:+WhiteBoxAPI: what
//! the tests' harness asks to know which of them are for this VM.

use crate::native::native_args::{NativeArgs, NativeFn};
use crate::runtime::gc::{Cause, Collection};
use crate::runtime::arguments::{final_flags, FlagValue};
use crate::runtime::jvm::*;
use crate::runtime::types::Slot;
use color_eyre::eyre::Result;

pub(crate) const WHITE_BOX: &str = "jdk/test/whitebox/WhiteBox";

/// CollectedHeap::Name
const SERIAL: i32 = 1;

impl JavaThread {
  pub(crate) fn lookup_jdk_test_whitebox(name: &str, type_str: &str) -> Option<NativeFn> {
    Some(match (name, type_str) {
      ("registerNatives", "()V") => |_, _, _, _, _| Ok(Slot::NONE),
      ("getVMPageSize", "()I") => |_, _, _, _, _| Ok(Slot::int(crate::runtime::arena::page_bytes() as i32)),
      ("getLibcName", "()Ljava/lang/String;") => |jt, _, _, _, _| jt.white_box_string(if cfg!(target_env = "musl") { "musl" } else { "glibc" }),
      #[cfg(target_arch = "x86_64")]
      ("getCPUFeatures", "()Ljava/lang/String;") => |jt, _, _, _, _| jt.white_box_string(&crate::runtime::vm_version::cpu_info()),
      ("fullGC", "()V") => |jt, _, _, _, _| { jt.do_gc_stw(Collection::FullClearingSoftReferences, Cause::WhiteBoxFullGc); Ok(Slot::NONE) },
      ("youngGC", "()V") => |jt, _, _, _, _| { jt.do_gc_stw(Collection::Young, Cause::WhiteBoxYoungGc); Ok(Slot::NONE) },
      // Serial, and it can't be chosen another.
      ("isGCSupported" | "isGCSelected", "(I)Z") => |_, args, _, _, _| Ok(Slot::int((args.params[0].as_int() == SERIAL) as i32)),
      ("isGCSelectedErgonomically", "()Z") => |_, _, _, _, _| Ok(Slot::int(1)),
      // What this VM doesn't have. JFR's classes load, but nothing is recorded.
      ("isJVMCISupportedByGC" | "hasLibgraal" | "isCDSIncluded" | "canWriteJavaHeapArchive" | "isJFRIncluded" | "isJVMTIIncluded"
        | "isDTraceIncluded" | "isAsanEnabled" | "isUbsanEnabled" | "isStatic", "()Z")
      | ("isGCSupportedByJVMCICompiler", "(I)Z") => |_, _, _, _, _| Ok(Slot::int(0)),
      ("getBooleanVMFlag", "(Ljava/lang/String;)Ljava/lang/Boolean;") => |jt, args, _, _, _| match jt.white_box_flag(args)? {
        Some(FlagValue::Bool(value)) => jt.call_and_resolve_method("java/lang/Boolean", "valueOf", "(Z)Ljava/lang/Boolean;", &[Slot::int(value as i32)]),
        _ => Ok(Slot::NULL),
      },
      ("getIntxVMFlag", "(Ljava/lang/String;)Ljava/lang/Long;") => |jt, args, _, _, _| match jt.white_box_flag(args)? {
        Some(FlagValue::Intx(value)) => jt.white_box_long(value as i64),
        _ => Ok(Slot::NULL),
      },
      ("getSizeTVMFlag", "(Ljava/lang/String;)Ljava/lang/Long;") => |jt, args, _, _, _| match jt.white_box_flag(args)? {
        Some(FlagValue::Size(value)) => jt.white_box_long(value as i64),
        _ => Ok(Slot::NULL),
      },
      // There are no flags of these types.
      ("getIntVMFlag" | "getUintVMFlag" | "getUintxVMFlag" | "getUint64VMFlag", "(Ljava/lang/String;)Ljava/lang/Long;")
      | ("getDoubleVMFlag", "(Ljava/lang/String;)Ljava/lang/Double;") => |_, _, _, _, _| Ok(Slot::NULL),
      ("getStringVMFlag", "(Ljava/lang/String;)Ljava/lang/String;") => |jt, args, _, _, _| match jt.white_box_flag(args)? {
        Some(FlagValue::Text(Some(value))) => jt.white_box_string(&value),
        _ => Ok(Slot::NULL),
      },
      _ => return None,
    })
  }

  /// GetVMFlag
  fn white_box_flag(&self, args: &NativeArgs) -> Result<Option<FlagValue>> {
    let name = args.params[0].as_ref();
    if name == 0 { return Ok(None); }
    Ok(final_flags().get(&vm!(self, heap).get_string(name)?))
  }

  fn white_box_string(&mut self, text: &str) -> Result<Slot> {
    Ok(Slot::obj_ref(vm!(self, heap).alloc_string(vm_mut!(self, class_loader), text)?))
  }

  fn white_box_long(&mut self, value: i64) -> Result<Slot> {
    self.call_and_resolve_method("java/lang/Long", "valueOf", "(J)Ljava/lang/Long;", &[Slot::long(value)])
  }
}
