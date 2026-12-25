//! java.lang.ref in the collector, with the threads that take its results. The expected
//! texts are HotSpot's (tests/classes/TestReferences.java).

#[cfg(test)]
mod tests {
    use crate::runtime::gc::Collection;
    use crate::runtime::jvm::{vm, JVM};
    use crate::runtime::types::Slot;
    use std::time::{Duration, Instant};

    fn vm_with_threads() -> JVM { in_frame(JVM::mock("tests/classes/", vec![], true)) }
    fn in_frame(jvm: color_eyre::Result<JVM>) -> JVM {
        let mut jvm = jvm.unwrap();
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        jvm
    }
    fn run(jvm: &mut JVM, case: &str) -> String {
        let text = jvm.call_and_resolve_method("TestReferences", case, "()Ljava/lang/String;", &[]).unwrap_or_else(|e| panic!("{case}: {e:?}"));
        jvm.java_string_value(text.as_ref()).unwrap()
    }
    fn check(cases: &[(&str, &str)]) {
        let mut jvm = vm_with_threads();
        for (case, expected) in cases { assert_eq!(run(&mut jvm, case), *expected, "{case}"); }
    }

    #[test]
    fn test_weak_references() {
        check(&[
            ("weak", "true true true true true true false"), ("weakInYoungCollection", "true"), ("weakChain", "true true true"),
            ("clearAndEnqueue", "null true true false null true null"), ("queues", "true 5000 true"), ("weakHashMap", "true -1"),
            ("internedStrings", "true true true"), ("threads", "0 true"),
        ]);
    }

    #[test]
    fn test_phantom_references() { check(&[("phantom", "true true null null true true"), ("cleaner", "true 1 1")]); }

    #[test]
    fn test_finalizers() {
        check(&[
            ("finalizers", "true 300"), ("resurrection", "true true true 7 false true true true 1 true"),
            ("failingConstructors", "true 200"), ("clones", "true 200"), ("compiled", "99900000 true 20000"),
        ]);
    }

    /// Soft references stay while there is memory, and all go before an OutOfMemoryError.
    #[test]
    fn test_soft_references() {
        let mut jvm = vm_with_threads();
        vm!(jvm, heap).gc.max = 64 << 20;
        assert_eq!(run(&mut jvm, "softKept"), "true");
        assert_eq!(run(&mut jvm, "softCleared"), "true true true");
        assert!(vm!(jvm, heap).gc.clear_count > 0);
    }

    /// Without threads nobody takes what is pending: it stays, and the references are cleared.
    #[test]
    fn test_no_reference_handler() {
        let mut jvm = in_frame(JVM::mock_no_threads("tests/classes/", vec![], true));
        let weak = jvm.call_and_resolve_method("TestReferences", "weakTo", "(Ljava/lang/ref/ReferenceQueue;)Ljava/lang/ref/WeakReference;", &[Slot::NULL]).unwrap();
        let weak = jvm.gc_root(weak.as_ref());
        jvm.do_gc_stw(Collection::Full, crate::runtime::gc::Cause::SystemGc);
        let field = |jvm: &mut JVM, object, name: &str| vm!(jvm, heap).get_obj_view(object).unwrap().get_field(name).unwrap().as_ref();
        assert_eq!(field(&mut jvm, weak.get(), "referent"), 0);
        // Those of the class library can be there too.
        let mut pending = vm!(jvm, heap).take_pending_references();
        assert!(!vm!(jvm, heap).has_pending_references());
        while pending != 0 && pending != weak.get() { pending = field(&mut jvm, pending, "discovered"); }
        assert_eq!(pending, weak.get());
    }

    /// The ReferenceHandler and the Finalizer of a VM end with it.
    #[test]
    fn test_vm_after_vm() {
        for _ in 0..3 {
            let mut jvm = vm_with_threads();
            assert_eq!(run(&mut jvm, "weak"), "true true true true true true false");
            let start = Instant::now();
            drop(jvm);
            // JVM::drop gives up after two seconds.
            assert!(start.elapsed() < Duration::from_millis(1900), "a thread doesn't end with its VM");
        }
    }
}
