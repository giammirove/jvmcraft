// Stack-discipline tests for invokevirtual + ireturn round-trips. 
//
// Goal: catch the class of bug that produced the Minecraft fbd.a:42 NPE —
// invokevirtual on an inherited method (e.g. Enum.ordinal() resolved on a
// subclass receiver) returns with the caller's operand stack short by one
// slot, so a downstream iaload reads garbage from below the frame's
// stack window.

#[cfg(test)]
mod tests {
  use crate::runtime::{jvm::JVM, types};

  fn make_jvm() -> JVM {
    JVM::mock("tests/classes/", vec![], true).unwrap()
  }

  // -----------------------------------------------------------------
  // Stack-delta + sentinel preservation across invokevirtual.
  //
  // The harness pushes a marker frame whose operand stack contains
  // SENTINEL slots BELOW the call window. After the invokevirtual
  // round-trip we assert (a) caller.stack_top moved by exactly the
  // expected delta and (b) the sentinels are bit-exact unchanged.
  // -----------------------------------------------------------------

  /// Sentinel pattern that's recognizable in dumps and unlikely to
  /// collide with valid heap refs (top byte = 0xDE, low byte counts).
  const SENTINELS: &[u64] = &[0xDEAD_BEEF_0000_0001,
                              0xDEAD_BEEF_0000_0002,
                              0xDEAD_BEEF_0000_0003];

  /// Plants sentinels at slots immediately preceding `args_start` in the
  /// arena buffer, then returns the caller frame's stack_top BEFORE the
  /// invoke (so the test can compare deltas).
  fn plant_sentinels_and_record_top(jvm: &mut JVM) -> usize {
    let frame = jvm.frames.last().unwrap();
    let stack_top = frame.stack_top;
    let stack_start = frame.stack_start;
    // Reserve room: write sentinels into 3 slots starting at stack_start.
    // These are valid operand-stack slots (within the frame's window) —
    // a correctly-behaving invokevirtual must not touch them.
    let buf = jvm.arena.buf_mut();
    for (i, &val) in SENTINELS.iter().enumerate() {
      let idx = stack_start + i;
      if idx < buf.len() {
        buf[idx] = types::Slot(val);
      }
    }
    // Manually advance stack_top past the sentinels so subsequent pushes
    // don't overwrite them.
    let frame = jvm.frames.last_mut().unwrap();
    frame.stack_top = stack_top + SENTINELS.len();
    frame.stack_top
  }

  fn assert_sentinels_intact(jvm: &JVM, marker_top: usize) {
    let frame = jvm.frames.last().unwrap();
    let stack_start = frame.stack_start;
    let buf = jvm.arena.buf();
    for (i, &val) in SENTINELS.iter().enumerate() {
      let idx = stack_start + i;
      let actual = buf[idx];
      assert_eq!(actual.0, val,
        "sentinel slot[{}] (idx={}) was clobbered: expected {:#x}, got {:#x} \
         (marker_top={}, stack_top={})",
        i, idx, val, actual.0, marker_top, frame.stack_top);
    }
  }

  /// End-to-end: plant sentinels, call testDoubleCall, assert ret==1 AND
  /// sentinels untouched. If the invokevirtual on Enum.ordinal() inside
  /// directOrdinalIaload writes the return value at the wrong slot, our
  /// sentinels will get clobbered.
  #[test]
  fn test_sentinel_preservation_across_inherited_invoke() {
    let mut jvm = make_jvm();
    // Push a no-op frame so we have a known stack_start to plant sentinels in.
    jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
    let marker_top = plant_sentinels_and_record_top(&mut jvm);

    let r = jvm.call_and_resolve_method(
      "TestInvokeReturnStack", "testDoubleCall", "()I", &[]).unwrap();
    assert_eq!(r, types::Slot::int(1),
      "testDoubleCall returned code {} (4 = NPE = Minecraft bug)", r.as_int());
    assert_sentinels_intact(&jvm, marker_top);
  }

  // -----------------------------------------------------------------
  // Direct unit test of the virtual_ic_dispatch klass-match contract.
  //
  // Well-typed Java + verifier prevents the buggy condition (klass
  // mismatch with divergent vtable slots) from ever reaching this
  // path — every Java fixture above passes regardless of whether the
  // fix is applied. The fix exists to harden against type-confusion
  // bugs *inside our JVM itself* (the actual root cause behind the
  // Minecraft fbd.a:42 NPE).
  //
  // To test the contract directly, we hand-forge a ResolvedVirtual
  // entry with `receiver_klass = klass A` then dispatch with a klass
  // B receiver on the operand stack. The contract: bail out (return
  // Ok(None)) so the slow path can re-resolve. Without the fix, the
  // function looks up klass B's vtable[A's slot] and may dispatch to
  // a wrong method entirely.
  // -----------------------------------------------------------------
  #[test]
  fn test_ic_klass_mismatch_bails_to_slow_path() {
    use crate::class_loader::class_file;
    use std::sync::Arc;
    use crate::runtime::jvm::vm_mut;

    let mut jvm = make_jvm();
    // Two unrelated classes (both extend Enum but have different vtable
    // layouts beyond Enum's). TestSwitchAxis declares idx()I and tag()
    // — those land in slots beyond Enum's. TestSwitchTag declares no
    // instance methods, so its vtable equals Enum's.
    jvm.init_class("TestSwitchTag").unwrap();
    vm_mut!(jvm, class_loader).load_class("TestSwitchAxis").unwrap();
    vm_mut!(jvm, class_loader).build_vtable("TestSwitchTag").unwrap();
    vm_mut!(jvm, class_loader).build_vtable("TestSwitchAxis").unwrap();

    // Pick a slot that exists in BOTH vtables but holds different
    // methods. Both inherit Enum's vtable verbatim — slot 0 holds the
    // same method in both. To create a mismatch, we extend TestSwitchTag's
    // vtable in-place with a synthetic entry pointing at an unrelated
    // method (java/lang/String.length:()I), then forge an IC entry
    // pointing at TestSwitchAxis's idx slot. If the buggy fast-path
    // reuses the cached vtable_slot against TestSwitchTag's vtable,
    // it will dispatch to the synthetic String.length entry — the
    // exact "wrong method dispatch" symptom from the Minecraft bug.
    let axis_idx_slot = vm_mut!(jvm, class_loader)
      .resolve_vtable_slot("TestSwitchAxis", "idx", "()I")
      .expect("TestSwitchAxis.idx()I should resolve");
    assert!(axis_idx_slot >= 0);

    // Pad TestSwitchTag's vtable so axis_idx_slot is in bounds, with a
    // synthetic entry that's CLEARLY different from Axis.idx — pointing
    // at java/lang/String.length:()I. If the fast path reuses the slot,
    // it will surface this method name in the dispatch result.
    {
      let length: *const _ = &**vm_mut!(jvm, class_loader).get("java/lang/String").unwrap().get_methods().iter().find(|m| m.get_name() == "length").unwrap();
      let tag_cf_mut = vm_mut!(jvm, class_loader).get_mut("TestSwitchTag").unwrap();
      while tag_cf_mut.vtable.len() <= axis_idx_slot as usize { tag_cf_mut.vtable.push(class_file::VTableEntry(length)); }
    }

    let axis_klass_ptr = vm_mut!(jvm, class_loader)
      .get("TestSwitchAxis").unwrap() as *const class_file::ClassFile;
    let tag_klass_ptr = vm_mut!(jvm, class_loader)
      .get("TestSwitchTag").unwrap() as *const class_file::ClassFile;
    assert_ne!(axis_klass_ptr, tag_klass_ptr);

    // Push a synthetic caller frame — we only need its class_ptr and
    // an unused CP slot to forge an IC entry.
    jvm
      .push_frame_from_class("TestInteger", "istore", "()V", &[])
      .unwrap();
    let caller_class_ptr = jvm.frames.last().unwrap().class_ptr;
    assert!(!caller_class_ptr.is_null());
    let caller_cf = unsafe { &*caller_class_ptr };

    let cp_index = (0..caller_cf.resolved_virtuals.len()).find(|&i| caller_cf.resolved_virtuals.get(i).is_none_or(|c| c.is_none()))
      .map(|i| i as u16)
      .expect("expected at least one unresolved CP slot");

    // Forge IC: receiver_klass = TestSwitchAxis, vtable_slot = Axis.idx.
    // Without the klass-match guard, dispatching with a TestSwitchTag
    // receiver looks up Tag's vtable[axis_idx_slot] — which we just made
    // point at String.length — and dispatches to the wrong method.
    caller_cf.resolved_virtuals.cell(cp_index as usize).set(
      class_file::ResolvedVirtual {
        declaring_class: Arc::from("TestSwitchAxis"),
        method_name: Arc::from("idx"),
        method_desc: Arc::from("()I"),
        arg_count: 0,
        is_native: false,
        vtable_slot: axis_idx_slot,
        receiver_klass: axis_klass_ptr as u64,
        linked_method: 0,
        cached_code: None,
        intrinsic: false,
        mono_fast: false,
        itable: None,
        native_link: crate::native::native_args::NativeLink::new(),
      });

    // Allocate a TestSwitchTag instance — the WRONG-typed receiver.
    let tag_ref = {
      let jvm_ref = &mut jvm;
      let heap_ptr = vm_mut!(jvm_ref, heap) as *mut crate::runtime::heap::Heap;
      let loader = vm_mut!(jvm_ref, class_loader) as *mut crate::class_loader::loader::ClassLoader;
      unsafe { (*heap_ptr).alloc_obj(&mut *loader, "TestSwitchTag").unwrap() }
    };

    let pre_frames = jvm.frames.len();
    jvm.push_stack(types::Slot::obj_ref(tag_ref)).unwrap();

    // Dispatch. Contract: klass mismatch → Ok(None) (slow path takes over).
    // Without the fix, virtual_ic_dispatch will dispatch through Tag's
    // vtable[axis_idx_slot] (which we set to String.length) and push
    // a new frame for that wrong method — observable as frames.len()
    // increasing or as Ok(Some(())) returned.
    let result = jvm.virtual_ic_dispatch(caller_class_ptr, cp_index);

    assert!(matches!(result, Ok(None)),
      "IC must bail to slow path on klass mismatch; got {:?}", result);
    assert_eq!(jvm.frames.len(), pre_frames,
      "IC must NOT push a callee frame on klass mismatch — fix is missing");
  }
}
