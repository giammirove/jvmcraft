/// jcstress corpus integration tests.
/// Runs the real openjdk/jcstress sample corpus via the reflective JcsRunner.
/// Each test invokes JcsRunner.main([className, iters]) and asserts no FORBIDDEN.
///
/// Run: cargo test --release jcstress -- --test-threads=1
///
/// --test-threads=1 is recommended for reliable results: each test spawns 2+
/// OS threads per iteration (10k × 2 = 20k thread create/join cycles). Running
/// many tests in parallel can cause thread starvation under heavy load. Without
/// --test-threads=1, tests may spuriously timeout on loaded machines but will
/// pass on machines with available cores. Same reason real jcstress forks a
/// separate JVM per test.
#[cfg(test)]
mod tests {
    use crate::runtime::{jvm::JVM, types};

    fn make_jvm() -> JVM {
        JVM::mock("tests/classes/", vec![], true).unwrap()
    }

    const JCSTRESS_ITERS: i32 = 10_000;

    fn run_jcstress(class_name: &str, iters: i32) -> i32 {
        let mut jvm = make_jvm();
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        run_jcstress_on(&mut jvm, class_name, iters)
    }

    fn run_jcstress_on(jvm: &mut JVM, class_name: &str, iters: i32) -> i32 {
        let s1 = crate::runtime::jvm::vm!(jvm, heap).alloc_string(crate::runtime::jvm::vm_mut!(jvm, class_loader), class_name).unwrap();
        let s2 = crate::runtime::jvm::vm!(jvm, heap).alloc_string(crate::runtime::jvm::vm_mut!(jvm, class_loader), &iters.to_string()).unwrap();
        let elements = vec![types::Slot::obj_ref(s1), types::Slot::obj_ref(s2)];
        let arr = crate::runtime::jvm::vm!(jvm, heap).alloc_array("Ljava/lang/String;", elements, 2).unwrap();
        let result = jvm.call_and_resolve_method(
            "JcsRunner", "main", "([Ljava/lang/String;)V",
            &[types::Slot::obj_ref(arr)],
        );
        match result {
            Ok(_) => 0,
            Err(e) => {
                let msg = format!("{}", e);
                if msg.contains("SystemExit(0)") || msg.contains("shutdown") { 0 }
                else { 1 }
            }
        }
    }

    /// Single-bootstrap corpus test: boots ONE JVM and runs all 66 tests
    /// sequentially. ~60x faster than 66 individual tests (eliminates redundant
    /// bootstraps). Use `cargo test --release jcstress_corpus -- --ignored` for the fast path.
    #[test]
    #[ignore] // SLOW (~45 min): run explicitly with --ignored or --include-ignored
    fn jcstress_corpus() {
        let mut jvm = make_jvm();
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        let classes = [
            "org.openjdk.jcstress.samples.api.API_01_Simple",
            "org.openjdk.jcstress.samples.api.API_02_Arbiters",
            "org.openjdk.jcstress.samples.api.API_04_Nesting",
            "org.openjdk.jcstress.samples.api.API_05_SharedMetadata",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_01_SynchronizedBarriers",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_02_MultiCopyAtomic",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_03_NonMCA_Coherence",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_04_LosingUpdates",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_05_MisplacedVolatile",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_06_SemiSynchronized",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_07_SemiVolatile",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_08_ArrayVolatility",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_09_WrongReleaseOrder",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_10_WrongListReleaseOrder",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_11_WrongAcquireOrder",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_12_WrongAcquireReleaseOrder",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_13_VolatileVsFinal",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_14_SynchronizedAreNotFences",
            "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_15_VolatilesAreNotFences",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_01_DataRaces",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_03_WordTearing",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_05_Coherence",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_06_Causality",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_07_Consensus",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_08_Finals",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_09_BenignRaces",
            "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_10_OOTA",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_01_BrokenFactory",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_02_BrokenNulls",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_03_Basic",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_04_BrokenOneShot",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_05_WrapperOneShot",
            "org.openjdk.jcstress.samples.primitives.lazy.Lazy_06_FencedOneShot",
            "org.openjdk.jcstress.samples.primitives.library.Library_01_CHM",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_01_PetersonAlgorithm",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_02_DekkerAlgorithm",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_03_SpinLock",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_04_Synchronized",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_05_ReentrantLock",
            "org.openjdk.jcstress.samples.primitives.mutex.Mutex_06_Semaphore",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_01_UncontendedSuccess",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_02_ContendedSuccess",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_03_ConflictSameValue",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_04_ConflictCoherence",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_05_AcquireOnSuccess",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_06_ReleaseOnSuccess",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_07_AcquireOnFailure",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_08_ReleaseOnFailure",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_09_GAS_Effects",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_10_FailureWitness",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_11_FailureWitnessRWL",
            "org.openjdk.jcstress.samples.primitives.rmw.RMW_12_FailureWitnessLoops",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_01_BrokenUnsynchronized",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_02_BrokenVolatile",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_03_InefficientCAS",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_04_InefficientSynchronized",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_05_DCL",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_06_AcquireReleaseDCL",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_07_BrokenNonVolatileDCL",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_08_FinalWrapper",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_09_Holder",
            "org.openjdk.jcstress.samples.primitives.singletons.Singleton_10_ThreadLocalWitness",
            "org.openjdk.jcstress.samples.problems.classic.Classic_01_DiningPhilosophers",
            "org.openjdk.jcstress.samples.problems.classic.Classic_02_ProducerConsumerProblem",
            "org.openjdk.jcstress.samples.problems.racecondition.RaceCondition_01_RMW",
            "org.openjdk.jcstress.samples.problems.racecondition.RaceCondition_02_CheckThenReact",
        ];
        let mut failed = Vec::new();
        for cls in &classes {
            let rc = run_jcstress_on(&mut jvm, cls, JCSTRESS_ITERS);
            if rc != 0 { failed.push(*cls); }
        }
        assert!(failed.is_empty(), "jcstress FAILED: {:?}", failed);
    }

    macro_rules! jcstress_test {
        ($name:ident, $class:expr) => {
            #[test]
            #[ignore] // SLOW: run explicitly with cargo test jcstress -- --ignored
            fn $name() {
                let rc = run_jcstress($class, JCSTRESS_ITERS);
                assert_eq!(rc, 0, "jcstress {} FAILED", $class);
            }
        };
    }

    // ── API ──────────────────────────────────────────────────────────────────
    jcstress_test!(jcstress_api_api_01_simple, "org.openjdk.jcstress.samples.api.API_01_Simple");
    jcstress_test!(jcstress_api_api_02_arbiters, "org.openjdk.jcstress.samples.api.API_02_Arbiters");
    jcstress_test!(jcstress_api_api_04_nesting, "org.openjdk.jcstress.samples.api.API_04_Nesting");
    jcstress_test!(jcstress_api_api_05_sharedmetadata, "org.openjdk.jcstress.samples.api.API_05_SharedMetadata");

    // ── JMM advanced ─────────────────────────────────────────────────────────
    jcstress_test!(jcstress_jmm_advanced_01_synchronized_barriers, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_01_SynchronizedBarriers");
    jcstress_test!(jcstress_jmm_advanced_02_multicopyatomic, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_02_MultiCopyAtomic");
    jcstress_test!(jcstress_jmm_advanced_03_nonmca_coherence, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_03_NonMCA_Coherence");
    jcstress_test!(jcstress_jmm_advanced_04_losingupdates, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_04_LosingUpdates");
    jcstress_test!(jcstress_jmm_advanced_05_misplacedvolatile, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_05_MisplacedVolatile");
    jcstress_test!(jcstress_jmm_advanced_06_semisynchronized, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_06_SemiSynchronized");
    jcstress_test!(jcstress_jmm_advanced_07_semivolatile, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_07_SemiVolatile");
    jcstress_test!(jcstress_jmm_advanced_08_arrayvolatility, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_08_ArrayVolatility");
    jcstress_test!(jcstress_jmm_advanced_09_wrongreleaseorder, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_09_WrongReleaseOrder");
    jcstress_test!(jcstress_jmm_advanced_10_wronglistreleaseorder, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_10_WrongListReleaseOrder");
    jcstress_test!(jcstress_jmm_advanced_11_wrongacquireorder, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_11_WrongAcquireOrder");
    jcstress_test!(jcstress_jmm_advanced_12_wrongacquirereleaseorder, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_12_WrongAcquireReleaseOrder");
    jcstress_test!(jcstress_jmm_advanced_13_volatilevsfinal, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_13_VolatileVsFinal");
    jcstress_test!(jcstress_jmm_advanced_14_synchronized_not_fences, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_14_SynchronizedAreNotFences");
    jcstress_test!(jcstress_jmm_advanced_15_volatiles_not_fences, "org.openjdk.jcstress.samples.jmm.advanced.AdvancedJMM_15_VolatilesAreNotFences");

    // ── JMM basic ────────────────────────────────────────────────────────────
    jcstress_test!(jcstress_jmm_basic_01_dataraces, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_01_DataRaces");
    jcstress_test!(jcstress_jmm_basic_03_wordtearing, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_03_WordTearing");
    jcstress_test!(jcstress_jmm_basic_05_coherence, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_05_Coherence");
    jcstress_test!(jcstress_jmm_basic_06_causality, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_06_Causality");
    jcstress_test!(jcstress_jmm_basic_07_consensus, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_07_Consensus");
    jcstress_test!(jcstress_jmm_basic_08_finals, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_08_Finals");
    jcstress_test!(jcstress_jmm_basic_09_benignraces, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_09_BenignRaces");
    jcstress_test!(jcstress_jmm_basic_10_oota, "org.openjdk.jcstress.samples.jmm.basic.BasicJMM_10_OOTA");

    // ── Lazy initialization ──────────────────────────────────────────────────
    jcstress_test!(jcstress_lazy_01_brokenfactory, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_01_BrokenFactory");
    jcstress_test!(jcstress_lazy_02_brokennulls, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_02_BrokenNulls");
    jcstress_test!(jcstress_lazy_03_basic, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_03_Basic");
    jcstress_test!(jcstress_lazy_04_brokenoneshot, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_04_BrokenOneShot");
    jcstress_test!(jcstress_lazy_05_wrapperoneshot, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_05_WrapperOneShot");
    jcstress_test!(jcstress_lazy_06_fencedoneshot, "org.openjdk.jcstress.samples.primitives.lazy.Lazy_06_FencedOneShot");

    // ── Library (ConcurrentHashMap) ──────────────────────────────────────────
    jcstress_test!(jcstress_library_01_chm, "org.openjdk.jcstress.samples.primitives.library.Library_01_CHM");

    // ── Mutex / synchronization ──────────────────────────────────────────────
    jcstress_test!(jcstress_mutex_01_peterson, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_01_PetersonAlgorithm");
    jcstress_test!(jcstress_mutex_02_dekker, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_02_DekkerAlgorithm");
    jcstress_test!(jcstress_mutex_03_spinlock, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_03_SpinLock");
    jcstress_test!(jcstress_mutex_04_synchronized, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_04_Synchronized");
    jcstress_test!(jcstress_mutex_05_reentrantlock, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_05_ReentrantLock");
    jcstress_test!(jcstress_mutex_06_semaphore, "org.openjdk.jcstress.samples.primitives.mutex.Mutex_06_Semaphore");

    // ── RMW (read-modify-write) ──────────────────────────────────────────────
    jcstress_test!(jcstress_rmw_01_uncontended, "org.openjdk.jcstress.samples.primitives.rmw.RMW_01_UncontendedSuccess");
    jcstress_test!(jcstress_rmw_02_contended, "org.openjdk.jcstress.samples.primitives.rmw.RMW_02_ContendedSuccess");
    jcstress_test!(jcstress_rmw_03_conflict_same_value, "org.openjdk.jcstress.samples.primitives.rmw.RMW_03_ConflictSameValue");
    jcstress_test!(jcstress_rmw_04_coherence, "org.openjdk.jcstress.samples.primitives.rmw.RMW_04_ConflictCoherence");
    jcstress_test!(jcstress_rmw_05_acquire, "org.openjdk.jcstress.samples.primitives.rmw.RMW_05_AcquireOnSuccess");
    jcstress_test!(jcstress_rmw_06_release, "org.openjdk.jcstress.samples.primitives.rmw.RMW_06_ReleaseOnSuccess");
    jcstress_test!(jcstress_rmw_07_acquire_fail, "org.openjdk.jcstress.samples.primitives.rmw.RMW_07_AcquireOnFailure");
    jcstress_test!(jcstress_rmw_08_release_fail, "org.openjdk.jcstress.samples.primitives.rmw.RMW_08_ReleaseOnFailure");
    jcstress_test!(jcstress_rmw_09_gas_effects, "org.openjdk.jcstress.samples.primitives.rmw.RMW_09_GAS_Effects");
    jcstress_test!(jcstress_rmw_10_failure_witness, "org.openjdk.jcstress.samples.primitives.rmw.RMW_10_FailureWitness");
    jcstress_test!(jcstress_rmw_11_failure_witness_rwl, "org.openjdk.jcstress.samples.primitives.rmw.RMW_11_FailureWitnessRWL");
    jcstress_test!(jcstress_rmw_12_failure_witness_loops, "org.openjdk.jcstress.samples.primitives.rmw.RMW_12_FailureWitnessLoops");

    // ── Singletons / DCL ─────────────────────────────────────────────────────
    jcstress_test!(jcstress_singleton_01_broken_unsync, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_01_BrokenUnsynchronized");
    jcstress_test!(jcstress_singleton_02_broken_volatile, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_02_BrokenVolatile");
    jcstress_test!(jcstress_singleton_03_inefficient_cas, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_03_InefficientCAS");
    jcstress_test!(jcstress_singleton_04_inefficient_sync, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_04_InefficientSynchronized");
    jcstress_test!(jcstress_singleton_05_dcl, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_05_DCL");
    jcstress_test!(jcstress_singleton_06_acqrel_dcl, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_06_AcquireReleaseDCL");
    jcstress_test!(jcstress_singleton_07_broken_nonvol_dcl, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_07_BrokenNonVolatileDCL");
    jcstress_test!(jcstress_singleton_08_final_wrapper, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_08_FinalWrapper");
    jcstress_test!(jcstress_singleton_09_holder, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_09_Holder");
    jcstress_test!(jcstress_singleton_10_threadlocal, "org.openjdk.jcstress.samples.primitives.singletons.Singleton_10_ThreadLocalWitness");

    // ── Classic problems ─────────────────────────────────────────────────────
    jcstress_test!(jcstress_classic_01_philosophers, "org.openjdk.jcstress.samples.problems.classic.Classic_01_DiningPhilosophers");
    jcstress_test!(jcstress_classic_02_producer_consumer, "org.openjdk.jcstress.samples.problems.classic.Classic_02_ProducerConsumerProblem");

    // ── Race conditions ──────────────────────────────────────────────────────
    jcstress_test!(jcstress_race_01_rmw, "org.openjdk.jcstress.samples.problems.racecondition.RaceCondition_01_RMW");
    jcstress_test!(jcstress_race_02_check_then_react, "org.openjdk.jcstress.samples.problems.racecondition.RaceCondition_02_CheckThenReact");
}
