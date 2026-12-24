//! `CpDescriptors` backed by a real `ClassFile` constant pool, so the dataflow
//! engine can resolve field/method descriptors and ldc reference-ness for a
//! method being analyzed.

use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use super::interp::{analyze, CpDescriptors, OopMapForMethod, OopMapAtBci};

// JVM_CONSTANT tags for ldc reference classification.
const TAG_CLASS: u8 = 7;
const TAG_STRING: u8 = 8;
const TAG_METHODHANDLE: u8 = 15;
const TAG_METHODTYPE: u8 = 16;
const TAG_DYNAMIC: u8 = 17;

/// Adapter: a `&ClassFile` viewed as the descriptor source for one of its
/// methods' bytecode.
pub struct ClassFileCp<'a> {
    pub class: &'a ClassFile,
}

impl<'a> CpDescriptors for ClassFileCp<'a> {
    fn field_descriptor(&self, idx: u16) -> String {
        // resolve_field_ref → (class, name, descriptor)
        match self.class.resolve_field_ref(idx) {
            Ok((_, _, desc)) => desc,
            Err(_) => "I".to_string(), // unresolved → treat as a single value cell
        }
    }

    fn method_descriptor(&self, idx: u16, is_dynamic: bool) -> String {
        if is_dynamic {
            match self.class.resolve_invokedynamic(idx) {
                Ok((_, _, descriptor)) => descriptor,
                Err(_) => "()V".to_string(),
            }
        } else {
            match self.class.resolve_method_ref(idx) {
                Ok((_, _, desc)) => desc,
                Err(_) => "()V".to_string(),
            }
        }
    }

    fn ldc_is_reference(&self, idx: u16) -> bool {
        // A reference-producing ldc loads a String, Class, MethodHandle,
        // MethodType, or a reference-typed dynamic constant. Integer/Float/Long/
        // Double load primitives.
        match self.class.constant_pool.tags.get(idx as usize).copied() {
            Some(TAG_STRING) | Some(TAG_CLASS) | Some(TAG_METHODHANDLE)
            | Some(TAG_METHODTYPE) => true,
            // A primitive one pushes a value.
            Some(TAG_DYNAMIC) => self.class.constant_pool.is_reference_dynamic(idx as usize),
            _ => false,
        }
    }
}

/// Analyze `method` of `class` and return its oop-map analysis. The collector
/// gets its maps from the `OopMapCache` of the class. Returns None if the method has no code.
pub fn analyze_method(class: &ClassFile, method: &MethodInfo) -> Option<OopMapForMethod> {
    let code_attr = method.get_code()?;
    let code = code_attr.get_code_vec();
    let max_locals = code_attr.get_max_locals() as usize;
    let max_stack = code_attr.get_max_stack() as usize;
    let descriptor = method.get_descriptor().to_string();
    let is_static = method.is_static();
    let handler_pcs: Vec<usize> = code_attr.handler_pcs();
    let exception_ranges = code_attr.exception_ranges();
    let cp = ClassFileCp { class };
    Some(analyze(code, max_locals, max_stack, &descriptor, is_static,
                 &handler_pcs, &exception_ranges, &cp))
}

/// Convenience: precise oop map at `bci` for `method` of `class`, recomputing the
/// analysis. Production code should cache `OopMapForMethod` and call
/// `OopMapForMethod::oop_map_at` directly; this is for tests / one-shots.
pub fn oop_map_at(class: &ClassFile, method: &MethodInfo, bci: usize) -> Option<OopMapAtBci> {
    let analysis = analyze_method(class, method)?;
    let code = method.get_code()?.get_code_vec();
    let cp = ClassFileCp { class };
    analysis.oop_map_at(code, bci, &cp)
}

/// `OopMapForMethod::monitors_at`, as above.
pub fn monitors_at(class: &ClassFile, method: &MethodInfo, bci: usize) -> Option<Vec<Vec<usize>>> {
    analyze_method(class, method)?.monitors_at(method.get_code()?.get_code_vec(), bci, &ClassFileCp { class })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::class_loader::loader::ClassLoader;
    use crate::runtime::oopmap::bytecodes::instruction_starts;

    /// Structural soundness over a REAL loaded class: analyze every concrete
    /// method and, at every instruction boundary, assert the oop map is
    /// well-formed (ref indices in range; stack refs within the live height).
    /// This exercises the engine on real javac output without needing a hand-
    /// computed expected map.
    fn check_all_methods(classname: &str) {
        let mut loader = ClassLoader::new();
        loader.load_class(classname).expect("load class");
        let class = loader.get(classname).expect("get class");
        let max_locals_ok = |m: &MethodInfo| m.get_code().map(|c| c.get_max_locals() as usize);

        for method in class.get_methods() {
            let Some(analysis) = analyze_method(class, method) else { continue };
            let code = method.get_code().unwrap().get_code_vec();
            let ml = max_locals_ok(method).unwrap();
            let cp = ClassFileCp { class };
            for bci in instruction_starts(code) {
                if let Some(map) = analysis.oop_map_at(code, bci, &cp) {
                    for &l in &map.local_refs {
                        assert!(l < ml, "{}.{}: local ref {} >= max_locals {}",
                            classname, method.get_name(), l, ml);
                    }
                    for &s in &map.stack_refs {
                        assert!(s < map.stack_height,
                            "{}.{}: stack ref {} >= height {}",
                            classname, method.get_name(), s, map.stack_height);
                    }
                }
            }
        }
    }

    #[test]
    fn test_object_methods_sound() {
        check_all_methods("java/lang/Object");
    }

    #[test]
    fn test_integer_methods_sound() {
        check_all_methods("java/lang/Integer");
    }

    #[test]
    fn test_string_methods_sound() {
        check_all_methods("java/lang/String");
    }

    /// REGRESSION (gc_while_waiting deadlock): in a `synchronized(o){ o.wait() }`
    /// lambda, the monitored object is saved in a local (`dup; astore_2`) and is
    /// live across the blocking `Object.wait()` invoke. The precise oop map at the
    /// wait bci MUST mark that local a reference — otherwise a moving GC fired
    /// while the thread is blocked in wait() won't relocate it, and the later
    /// `monitorexit` reads a stale (pre-move) oop and releases the wrong monitor.
    #[test]
    fn test_synchronized_wait_lambda_saves_monitor_local() {
        use crate::class_loader::class_file::ClassFile;
        // TestGcConcurrency lives in tests/classes (a user dir), not the jmods.
        // Parse the class file directly — the oop map only needs the CP + code.
        let class = Box::new(
            ClassFile::parse("tests/classes/TestGcConcurrency.class".to_string())
                .expect("parse TestGcConcurrency.class"));
        let class: &ClassFile = &class;
        let method = class.get_methods().iter()
            .find(|m| m.get_name().starts_with("lambda$testGcWhileWaiting$"))
            .expect("the lambda of testGcWhileWaiting");
        let code = method.get_code().unwrap().get_code_vec();
        let analysis = analyze_method(class, method).expect("analysis");
        let cp = ClassFileCp { class };
        // pc 8 = invokevirtual Object.wait(J)V. local_0 (the lock arg) and local_2
        // (the dup'd+astore'd monitor) both hold the lock and are live here.
        let map = analysis.oop_map_at(code, 8, &cp).expect("map at wait bci");
        assert!(map.local_refs.contains(&0), "local_0 (lock arg) must be a ref at the wait() invoke");
        assert!(map.local_refs.contains(&2),
            "local_2 (saved monitor) must be a ref at the wait() invoke — else a moving GC during wait() strands it");
    }

    /// REGRESSION (copygc publication crash): verifyPayload(int[], int) keeps its
    /// array param (local_0) live across a loop whose back-branch (pc 44 `goto 25`)
    /// is a GC safepoint poll. The precise oop map there MUST mark local_0 a ref,
    /// or a GC firing while a consumer is parked at that poll won't relocate the
    /// array → dangling ref after the from-space is freed → SIGSEGV.
    #[test]
    fn test_array_local_live_across_loop_backbranch() {
        use crate::class_loader::class_file::ClassFile;
        let class = Box::new(
            ClassFile::parse("tests/classes/TestGcConcurrency.class".to_string())
                .expect("parse TestGcConcurrency.class"));
        let class: &ClassFile = &class;
        let method = class.get_methods().iter()
            .find(|m| m.get_name() == "verifyPayload")
            .expect("verifyPayload");
        let code = method.get_code().unwrap().get_code_vec();
        let analysis = analyze_method(class, method).expect("analysis");
        let cp = ClassFileCp { class };
        // pc 44 = goto 25 (loop back-branch / safepoint poll). local_0 = int[] a.
        for bci in [30usize, 44] {
            let map = analysis.oop_map_at(code, bci, &cp)
                .unwrap_or_else(|| panic!("no map at bci {bci}"));
            assert!(map.local_refs.contains(&0),
                "local_0 (int[] a) must be a ref at bci {bci}; map.local_refs={:?}", map.local_refs);
        }
    }

    /// REGRESSION (copygc cross-thread held-ref crash): a consumer loads refs
    /// from shared structures into locals 1/2/3, then spins in a barrier loop
    /// (back-branch pc 43 `goto 34` = GC poll) that does NOT read those locals;
    /// they're used only AFTER the loop. HotSpot's GenerateOopMap marks a slot a
    /// root iff it HOLDS a reference (type), NOT iff it is used later — so
    /// locals 1/2/3 MUST be refs at pc 34/43, or a GC while a consumer is parked
    /// in the spin loop won't evacuate them → stale ref after the from-space is
    /// freed → SIGSEGV. This is the deterministic ~40%-repro crash.
    #[test]
    fn test_ref_local_live_across_spin_loop_not_used_in_loop() {
        use crate::class_loader::class_file::ClassFile;
        let class = Box::new(
            ClassFile::parse("tests/classes/TestGcConcurrency.class".to_string())
                .expect("parse TestGcConcurrency.class"));
        let class: &ClassFile = &class;
        let method = class.get_methods().iter()
            .find(|m| m.get_name().starts_with("lambda$testGcCrossThreadHeldRef"))
            .expect("lambda$testGcCrossThreadHeldRef");
        let code = method.get_code().unwrap().get_code_vec();
        let analysis = analyze_method(class, method).expect("analysis");
        let cp = ClassFileCp { class };
        // pc 34 = getstatic releaseBarrier (loop head), pc 43 = goto 34 (back-branch poll).
        for bci in [34usize, 43] {
            let map = analysis.oop_map_at(code, bci, &cp)
                .unwrap_or_else(|| panic!("no map at bci {bci}"));
            for local in [1u16, 2, 3] {
                assert!(map.local_refs.contains(&(local as usize)),
                    "local_{local} (ref held across spin loop) must be a root at bci {bci}; \
                     map.local_refs={:?}", map.local_refs);
            }
        }
    }

    /// REGRESSION (worldgen wild-ref crash, conversion-opcode gap): the abstract
    /// interpreter had 6 numeric conversion bytecodes mis-grouped and `f2d`/`d2l`
    /// entirely omitted. Hitting an omitted opcode made it `got_error` there and
    /// mark the ENTIRE rest of the method unreachable → `oop_map_at` returns None
    /// past that point → zero precise roots for such a frame → every live ref
    /// stranded on GC. Minecraft's VoxelShape math (`dsq.a`, heavy `f2d`) crashed
    /// this way; the STW_MISSED_ROOT detector named it from a live run.
    /// `TestOopMap.conversions` holds a reference local (`keep`, the int[]) live
    /// ACROSS f2d/d2l/l2d, so if any conversion errored the block would be
    /// unreachable and `keep` would vanish from the map at the later arraylength.
    #[test]
    fn test_conversion_opcodes_do_not_kill_block() {
        use crate::class_loader::class_file::ClassFile;
        let class = Box::new(
            ClassFile::parse("tests/classes/TestOopMap.class".to_string())
                .expect("parse TestOopMap.class — run `make` / javac tests/classes/TestOopMap.java"));
        let class: &ClassFile = &class;
        let method = class.get_methods().iter()
            .find(|m| m.get_name() == "conversions")
            .expect("TestOopMap.conversions");
        let code = method.get_code().unwrap().get_code_vec();
        let analysis = analyze_method(class, method).expect("analysis");
        let cp = ClassFileCp { class };
        // EVERY instruction boundary must be reachable. A conversion opcode with
        // a wrong/missing stack effect makes the abstract interpreter `got_error`
        // at that bytecode and stop merging into the blocks that follow → those
        // become unreachable → oop_map_at returns None for their bcis. That's the
        // exact dsq.a failure (the f2d block died, taking every later VoxelShape
        // local with it). Assert no reachable-looking bci maps to None.
        use crate::runtime::oopmap::bytecodes::instruction_starts;
        for bci in instruction_starts(code) {
            assert!(analysis.oop_map_at(code, bci, &cp).is_some(),
                "bci {bci} is unreachable — a conversion opcode (f2d/d2l/l2d/…) killed \
                 its block's forward flow; the analyzer mis-handled a numeric \
                 conversion bytecode");
        }
        // And `keep` (local_3) is still a live root in the branch-join block (bci
        // 57 = arraylength), reached only by merging the entry block's exit —
        // proving the conversions were interpreted with correct stack effects.
        let map = analysis.oop_map_at(code, 57, &cp).expect("map at bci 57");
        assert!(map.local_refs.contains(&3),
            "local_3 (int[] keep) must be a ref at bci 57 (branch join, after f2d/d2l/l2d); \
             local_refs={:?}", map.local_refs);
    }

    /// REGRESSION (worldgen wild-ref crash, exception-edge gap): a reference local
    /// FIRST assigned inside a try-block and read after it. HotSpot merges the
    /// live locals into the handler at every trappable bci (`do_exception_edge`);
    /// our analyzer previously pre-seeded handlers with method-ENTRY locals only,
    /// so a local assigned inside the try was UNINIT in the handler state, and the
    /// handler path rejoining the main flow downgraded it to a non-ref → missed
    /// root. Minecraft's `Main.main` (28 ref locals assigned in a world-load
    /// try-block, live at a later `CompletableFuture.get()`) crashed this way.
    /// `TestOopMap.localsAssignedInTry` assigns a/b/c (locals 2/3/4) inside a try
    /// and uses them at a trappable `charAt` (bci 28) still inside it.
    #[test]
    fn test_locals_assigned_in_try_are_roots() {
        use crate::class_loader::class_file::ClassFile;
        let class = Box::new(
            ClassFile::parse("tests/classes/TestOopMap.class".to_string())
                .expect("parse TestOopMap.class — run `make` / javac tests/classes/TestOopMap.java"));
        let class: &ClassFile = &class;
        let method = class.get_methods().iter()
            .find(|m| m.get_name() == "localsAssignedInTry")
            .expect("TestOopMap.localsAssignedInTry");
        let code = method.get_code().unwrap().get_code_vec();
        let analysis = analyze_method(class, method).expect("analysis");
        let cp = ClassFileCp { class };
        // bci 28 = `charAt` (trappable), inside the try, after a/b/c are stored.
        let map = analysis.oop_map_at(code, 28, &cp).expect("map at bci 28");
        for l in [2usize, 3, 4] {
            assert!(map.local_refs.contains(&l),
                "local_{l} (ref assigned inside try, live at the throwing bci) must be \
                 a ref at bci 28; local_refs={:?}", map.local_refs);
        }
        // The handler block at bci 51 (astore_2 catches the RuntimeException):
        // its entry state must carry a/b/c as refs too (they're live when the
        // covered instructions throw). local_5 (`ch`, an int) must NOT be a ref.
        let hmap = analysis.oop_map_at(code, 51, &cp).expect("map at handler bci 51");
        assert!(!hmap.local_refs.contains(&5),
            "local_5 (char/int) must NOT be a ref in the handler; local_refs={:?}",
            hmap.local_refs);
    }

    /// A method with a known reference parameter: `String.equals(Object)`. At
    /// entry, locals 0 (`this`) and 1 (the Object arg) must be references.
    #[test]
    fn test_string_equals_entry_refs() {
        let mut loader = ClassLoader::new();
        loader.load_class("java/lang/String").unwrap();
        let class = loader.get("java/lang/String").unwrap();
        let method = class.get_methods().iter()
            .find(|m| m.get_name() == "equals" && m.get_descriptor() == "(Ljava/lang/Object;)Z")
            .expect("String.equals(Object)");
        let map = oop_map_at(class, method, 0).expect("entry map");
        assert!(map.local_refs.contains(&0), "this is a ref at entry");
        assert!(map.local_refs.contains(&1), "Object param is a ref at entry");
    }

}
