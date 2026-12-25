//! GC-vs-blocking-native deadlock regression tests.
//!
//! Gated on `gc` + `tlab` (the only build where stop-the-world collection +
//! per-thread TLABs interact). Each test drives a `TestGcConcurrency` method
//! that spawns threads blocking in a native (Thread.sleep / LockSupport.park /
//! Object.wait) and then allocates hard so a real GC fires while those threads
//! are blocked.
//!
//! The bug class these guard against: a blocking native that fails to
//! `transition_to_native` leaves its thread registered `IN_JAVA`, so the GC
//! coordinator's stop-the-world wait loop waits on it forever and the VM
//! deadlocks. See the kevent fix in native_args.rs.
//!
//! Crucially, the JVM work runs on a spawned thread guarded by a wall-clock
//! watchdog: a deadlock makes the test FAIL (timeout) instead of hanging the
//! whole suite forever.


#[cfg(test)]
mod tests {
    use crate::runtime::{jvm::JVM, jvm::vm, types};
    use std::sync::mpsc;
    use std::time::Duration;

    /// A low GC threshold (4 MB) so the per-test `churn()` allocation reliably
    /// crosses it and fires at least one collection while workers are blocked.
    /// Set AFTER bootstrap (bootstrap itself allocates far more than this).
    const TEST_GC_THRESHOLD_BYTES: usize = 4 * 1024 * 1024;

    /// Run `TestGcConcurrency.<method>()I` on a worker thread under a watchdog.
    /// Returns the method's int result, or panics with a clear message if the
    /// VM deadlocked (watchdog timeout) — turning a hang into a test failure.
    fn run_guarded(method: &'static str) {
        run_guarded_thresh(method, TEST_GC_THRESHOLD_BYTES);
    }

    /// As `run_guarded` but with a caller-chosen GC threshold. `usize::MAX`
    /// effectively disables GC (isolates a bug from the collector).
    fn run_guarded_thresh(method: &'static str, threshold: usize) {
        let (tx, rx) = mpsc::channel::<color_eyre::Result<types::Slot>>();
        let handle = std::thread::Builder::new()
            .name(format!("gc-conc-{method}"))
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
                // Force GC pressure: lower the threshold now that bootstrap's
                // (much larger) allocations are done. TEST_GC_THRESHOLD env
                // overrides it (debugging knob — crank GC frequency way up to
                // catch a rare evacuation race deterministically).
                let threshold = std::env::var("TEST_GC_THRESHOLD")
                    .ok().and_then(|s| s.parse().ok()).unwrap_or(threshold);
                vm!(jvm, heap).gc.threshold = threshold;
                // A frame must be on the stack before resolving a static call,
                // matching the existing thread-stress harnesses.
                jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
                let r = jvm.call_and_resolve_method("TestGcConcurrency", method, "()I", &[]);
                let _ = tx.send(r);
            })
            .expect("spawn gc-conc worker");

        // Generous watchdog: real GCs + sleeping workers take a moment, but a
        // genuine STW deadlock never completes. 60s separates the two cleanly.
        match rx.recv_timeout(Duration::from_secs(60)) {
            Ok(res) => {
                let slot = res.unwrap_or_else(|e| panic!("{method} errored: {e:?}"));
                let _ = handle.join();
                assert_eq!(
                    slot, types::Slot::int(1),
                    "{method} failed (got {slot:?}) — expected 1"
                );
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!(
                    "{method} DEADLOCKED: no result in 60s. A thread blocked in a \
                     native is likely registered IN_JAVA (missing \
                     transition_to_native), so the GC coordinator's stop-the-world \
                     wait loop never drains. See native_args.rs kevent fix."
                );
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("{method} worker panicked before returning a result");
            }
        }
    }

    /// Collections back to back: a thread still waking from one must have its
    /// frames scanned by the next.
    #[test]
    fn test_gc_back_to_back() {
        let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        let r = jvm.call_and_resolve_method("TestBackToBackGc", "test", "()I", &[]).unwrap();
        assert_eq!(r, types::Slot::int(0));
    }

    /// A collection at each place where a thread can have to wait for another one. Its frame
    /// is in the middle of an instruction there, and natives have references in variables.
    /// Both went wrong only when a wait and a collection met: `test_gc_lambda_bootstrap_storm`
    /// crashed once in a few runs. Here they always meet.
    #[test]
    fn test_gc_wherever_a_thread_can_wait() {
        let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
        vm!(jvm, heap).gc.stress_waits = true;
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        for method in ["testGcLambdaBootstrapSingle", "testGcWhileWaiting"] {
            let r = jvm.call_and_resolve_method("TestGcConcurrency", method, "()I", &[]).unwrap();
            assert_eq!(r, types::Slot::int(1), "{method}");
        }
        assert!(vm!(jvm, heap).gc.gc_count > 100, "no collections: {}", vm!(jvm, heap).gc.gc_count);
    }

    #[test]
    fn test_gc_while_sleeping() {
        run_guarded("testGcWhileSleeping");
    }

    #[test]
    fn test_gc_while_parked() {
        run_guarded("testGcWhileParked");
    }

    // Workers blocked in Object.wait() across real collections. This exercises
    // the MonitorTable-rekey-on-GC path: the shared `lock` object is evacuated
    // while workers are blocked in wait() holding its monitor; the collector must
    // rekey the monitor-table entry to the lock's new address, or a worker's
    // wait()-reacquire / monitorexit looks up the moved address, finds no entry,
    // gets a fresh unowned monitor, and deadlocks. (Was the pre-existing
    // "gc_while_waiting" hang — fixed by MonitorTable::rekey_after_gc.)
    #[test]
    fn test_gc_while_waiting() {
        run_guarded("testGcWhileWaiting");
    }

    // Mixed blocking states (sleep + park + Object.wait) across collections. The
    // waiter exercises the same MonitorTable-rekey path as test_gc_while_waiting;
    // the sleeper/parker confirm the rekey doesn't disturb non-monitor blockers.
    #[test]
    fn test_gc_while_mixed_blocking() {
        run_guarded("testGcWhileMixedBlocking");
    }

    // Object-only churn from many threads (no arrays): StringBuilder + Integer
    // boxing graphs evacuated under concurrent collections.
    #[test]
    fn test_gc_stress_many_threads_objects_only() {
        run_guarded("testGcStressManyThreadsObjectsOnly");
    }

    // Single-threaded heavy churn: GCs fire at the main thread's own safepoint
    // polls (it is always the coordinator, never parks). Covers the evacuation
    // core without the STW coordination path.
    #[test]
    fn test_gc_stress_single_thread() {
        run_guarded("testGcStressSingleThread");
    }

    // Pure int[] churn (no boxing/StringBuilder): primitive-array allocation +
    // evacuation; the allocation-boundary safepoint poll under array alloc.
    #[test]
    fn test_gc_stress_arrays_only() {
        run_guarded("testGcStressArraysOnly");
    }

    // Ref-field objects (StringBuilder, no arrays): Cheney scan of object
    // ref_slots during evacuation.
    #[test]
    fn test_gc_stress_ref_objects() {
        run_guarded("testGcStressRefObjects");
    }

    // IntegerCache (Integer.valueOf) + array: cached boxed Integers stay live
    // across collections (heap-root evacuation of the integer cache).
    #[test]
    fn test_gc_stress_int_cache() {
        run_guarded("testGcStressIntCache");
    }

    // Full StringBuilder append-chain + String literal + growth: invokedynamic
    // string-concat MH graphs surviving collections.
    #[test]
    fn test_gc_stress_string_concat() {
        run_guarded("testGcStressStringConcat");
    }

    // String-literal ldc + array: interned String roots evacuated correctly.
    #[test]
    fn test_gc_stress_string_literal() {
        run_guarded("testGcStressStringLiteral");
    }

    // StringBuilder array-growth (arraycopy + value reassign): the backing byte[]
    // is reallocated mid-churn; both old and new must evacuate consistently.
    #[test]
    fn test_gc_stress_sb_growth() {
        run_guarded("testGcStressSbGrowth");
    }

    // 8 worker threads + main all allocating hard while real collections fire.
    // Formerly SIGSEGV'd ~half the time: the GC poll fired INSIDE the TLAB
    // allocator (mid-bytecode — newarray's count popped, array result not yet
    // pushed), so the operand stack matched no bci's precise oop map. The map at
    // the advanced pc labeled the not-yet-pushed result slot a reference, and the
    // copying collector "evacuated" that stale/primitive value, corrupting it.
    // Fixed by polling at the allocation BYTECODE BOUNDARY (stack in entry state,
    // matching the oop map) — 1:1 with HotSpot's template interpreter.
    #[test]
    fn test_gc_stress_many_threads() {
        run_guarded("testGcStressManyThreads");
    }

    // Workers stay alive (spinning) past all GCs, so no worker has EXITED while
    // collections run — exercises evacuation of frames belonging to threads that
    // are concurrently executing bytecode, not just exited/parked ones.
    #[test]
    fn test_gc_stress_workers_stay_alive() {
        run_guarded("testGcStressWorkersStayAlive");
    }

    // CROSS-THREAD OBJECT PUBLICATION under GC (was the park.log worldgen SIGSEGV):
    // 8 producers publish freshly-allocated int[]s (with allocation churn) into
    // shared structures (volatile Object[], AtomicReferenceArray,
    // ConcurrentHashMap) while 8 consumers read them straight back and touch
    // header+elements. Formerly SEGV'd ~1/30 (a consumer read a stale ref to a
    // just-evacuated object). FIXED by the WorldLock stop-the-world (a mutator
    // cannot run bytecode while the collector evacuates). Now a standing test.
    #[test]
    fn test_gc_stress_publication() {
        run_guarded("testGcStressPublication");
    }

    // DETERMINISTIC evacuation harness (no threads, no timing): build object
    // graphs reachable only through a shared structure, null the direct locals,
    // System.gc() (now wired to force a real STW collection), read back + verify.
    // Reproduces a missed root / Cheney gap 100% if one exists; the return code
    // names the culprit structure (-1..-7, see the Java method). Runs at a tiny
    // threshold so churn between gc()s forces real evacuation.
    #[test]
    fn test_gc_deterministic_evac() {
        run_guarded_thresh("testGcDeterministicEvac", 256 * 1024);
    }

    // DETERMINISTIC concurrent evacuation: 8 workers hold fresh arrays in locals,
    // park at a barrier, main forces GCs while they're parked, workers then verify
    // their locals survived. Tests precise frame-root evacuation of PARKED threads
    // with no timing dependence — if a parked thread's locals aren't evacuated,
    // this fails 100%. usize::MAX threshold so ONLY the explicit System.gc()s run
    // (isolates forced-GC evacuation of parked-thread roots).
    #[test]
    fn test_gc_concurrent_evac_deterministic() {
        // Low threshold: workers' OWN allocation polls trigger GCs too (not just
        // the main thread's explicit System.gc()), matching the stress test's
        // allocation-triggered collections while refs are live.
        run_guarded_thresh("testGcConcurrentEvacDeterministic", 256 * 1024);
    }

    // CROSS-THREAD HELD-REF across GC: 8 consumers each load a ref OUT of a
    // shared structure (Object[] / ConcurrentHashMap / volatile field) into a
    // local, park holding it, main forces GCs, consumers verify the ref they read
    // pre-GC still points at valid contents. Formerly SEGV'd ~40% (a consumer's
    // stack copy of a moved ref wasn't evacuated in lockstep). FIXED by the
    // WorldLock: a consumer parked at a poll has its precise roots evacuated and
    // cannot resume until the collection releases the exclusive world guard.
    #[test]
    fn test_gc_cross_thread_held_ref() {
        run_guarded_thresh("testGcCrossThreadHeldRef", 256 * 1024);
    }

    // Control: SAME race with GC effectively DISABLED (usize::MAX threshold).
    // This PASSES reliably (20/20+) — proving the corruption REQUIRES the copying
    // collector (it is a GC evacuation bug, not a pure publication/ordering race).
    // Kept as an active (non-ignored) regression + the bisect control.
    #[test]
    fn test_gc_stress_publication_no_gc() {
        run_guarded_thresh("testGcStressPublication", usize::MAX);
    }

    // ── invokedynamic / lambda BOOTSTRAP under GC (correctness checker) ────────
    // These exercise the exact path of the LambdaMetafactory read-after-free:
    // bootstrapping many DISTINCT lambda / method-ref / string-concat call sites
    // while the arena churns and GCs fire. run_guarded_checked enables the
    // post-evacuation stale-root checker, so a bootstrap arg (or resulting frame
    // local) left dangling by a moving GC aborts AT THE GC naming the bci —
    // deterministically, in `cargo test`, instead of as a rare Minecraft crash.
    // A tiny threshold (256 KB) maximizes GC frequency during bootstrap.

    // NOTE: these use the plain harness: the post-evacuation
    // missed-root detector (JVMCRAFT_STW_MISSED_ROOT_CHECK) is too noisy
    // to gate on — its conservative full-frame scan flags dead operand slots that
    // merely point at a still-live (evacuated) object as "missed roots" (e.g. a
    // popped-frame leftover at bci=48 stack[0]), producing false positives on
    // correct code. So these tests instead exercise the real thing — bootstrap
    // many lambda/indy call sites under heavy GC — and rely on an ACTUAL
    // read-after-free crashing (which it will, loudly) rather than the detector.
    // For a targeted hunt, run under JVMCRAFT_COPYGC_MPROTECT=1 to fault at the
    // exact read site. A low threshold (256 KB) maximizes GC frequency.
    #[test]
    fn test_gc_lambda_bootstrap_single() {
        run_guarded_thresh("testGcLambdaBootstrapSingle", 256 * 1024);
    }

    #[test]
    fn test_gc_lambda_bootstrap_storm() {
        run_guarded_thresh("testGcLambdaBootstrapStorm", 256 * 1024);
    }

    // CallSite object read-after-MOVE across the invokedynamic bootstrap. Unlike
    // the two bootstrap-ARG tests above, this targets the linkage of an
    // invokedynamic that held the *CallSite object's* ref (a raw heap address) across
    // calls of Java code — bootstrap bytecode that can trigger a moving GC
    // and relocate the CallSite, after which get_obj_view(callsite_ref) / the
    // vmentry_info re-read deref a dangling from-space address. This was the
    // Minecraft-worldgen SEGV in exec_invokedynamic's closure (~90s in, under
    // copygc, during the registry Codec reload); a gc,tlab (non-copygc) build did
    // NOT crash → moving-GC-specific stale root. Fixed by pinning callsite_ref via
    // GcRoot and re-reading it after each GC-capable call.
    //
    // A low GC threshold (256 KB) + pre-link churn drives real collections
    // throughout the bootstrap/first-linkage of 150 distinct call sites, in the
    // same family as (and gated like) the bootstrap-ARG tests above: the stale
    // value lives in a NATIVE Rust local that no post-GC root scan can see, so the
    // only possible signal is a genuine deref of moved/freed memory FAULTING.
    //
    // HONEST LIMITATION: this synthetic bootstrap (string-concat + trivial lambda)
    // does NOT allocate enough INSIDE the bootstrap window to force the collector
    // to relocate the CallSite mid-window, so removing the fix does not reliably
    // crash it — the real worldgen trigger was the JDK registry Codec reload, whose
    // bootstrap runs heavy allocating bytecode during run_until_frame. For a
    // targeted reproduction, run the full Minecraft worldgen under copygc (see
    // project_worldgen_stall). This test's value is regression COVERAGE of the path
    // under GC pressure, not a deterministic fail-on-regression gate.
    #[test]
    fn test_gc_callsite_read_after_move() {
        run_guarded_thresh("testGcCallSiteReadAfterMove", 256 * 1024);
    }

    // ── RSS-consistency gate: committed-to-OS must track the LIVE set, not the
    //    total ALLOCATED, across many GCs ──────────────────────────────────────
    //
    // The invariant a copying collector MUST satisfy: after evacuating a small
    // live set out of a large churned heap, the physical memory the process holds
    // (bytes committed to the OS and not returned) stays ~proportional to the LIVE
    // set — NOT to the cumulative bytes ever allocated. We measure the ground truth
    // via arena::committed_to_os() (a global counter bumped on commit_run's
    // mprotect, dropped only when pages are ACTUALLY returned) rather than the
    // per-arena committed_bytes view, because a dead from-space arena is dropped
    // after a GC — so its view vanishes and a "freed but pages still resident" leak
    // is invisible to it. That per-arena blind spot is exactly what let the FREE
    // path report "FREED ~200MB reclaimed" while vmmap showed 11k live 2MB chunks.
    //
    // Driver: churnArraysOnly(N) allocates N×(256-int array) — each array is dead
    // by the next loop iteration, so the LIVE set is tiny (< 1 MB) no matter how
    // large N is. With a small GC threshold this fires many collections. If
    // reclamation works, committed_to_os() plateaus near the threshold+live; if the
    // collector evacuates-but-never-frees (or "frees" without returning pages),
    // committed_to_os() grows ~linearly with N and this asserts.
    //
    // GATE POLICY (intentional failing-red until reclamation is real): asserts the
    // bound UNCONDITIONALLY. It PASSES only when the active reclamation path
    // genuinely returns memory to the OS. Under the current default (FREE, which
    // keeps committed pages mapped per release_dead_from_space) it FAILS — by
    // design: it is the gate that says "RSS is not bounded, do not ship this as the
    // default." Enable a real-reclaim mode (JVMCRAFT_COPYGC_REUSE=1
    // [+ JVMCRAFT_COPYGC_MADVISE=1]) to see it go green; that is also the signal
    // that reuse is safe to make the default.
    #[test]
    fn test_gc_committed_tracks_live_not_allocated() {
        use crate::runtime::arena;
        let (tx, rx) = mpsc::channel::<color_eyre::Result<(usize, usize, usize)>>();
        let handle = std::thread::Builder::new()
            .name("gc-rss-consistency".to_string())
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
                // Small threshold → frequent GCs; the live set stays < 1 MB. We must
                // ALSO pin gc.max low: after each collection the adaptive policy
                // resets threshold to (live*2).max(initial_soft_threshold_for(max)),
                // and with an unset -Xmx that initial is 64 MB — which would swallow
                // the whole churn after GC #1 (only 1 GC ever fires). Clamping max to
                // 8 MB keeps the post-GC threshold ~8 MB so the churn re-crosses it
                // repeatedly and drives MANY collections (the point of the test:
                // reuse only shows its benefit from the 2nd GC onward).
                vm!(jvm, heap).gc.max = 8 * 1024 * 1024usize;
                vm!(jvm, heap).gc.threshold = 4 * 1024 * 1024usize;
                jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
                // Baseline AFTER bootstrap (bootstrap commits the boot arena; we
                // measure GROWTH from here, driven purely by the churn).
                let base = arena::committed_to_os();
                let r = jvm.call_and_resolve_method(
                    "TestGcConcurrency", "testGcStressArraysOnly", "()I", &[]);
                let after = arena::committed_to_os();
                let gcs = vm!(jvm, heap).gc.gc_count;
                let _ = tx.send(r.map(|_| (base, after, gcs)));
            })
            .expect("spawn gc-rss worker");

        match rx.recv_timeout(Duration::from_secs(120)) {
            Ok(res) => {
                let (base, after, gcs) = res.unwrap_or_else(|e| panic!("churn errored: {e:?}"));
                let _ = handle.join();
                let growth = after.saturating_sub(base);
                let max_heap = 8 * 1024 * 1024usize; // the pinned gc.max
                // The churn allocates ~20000×(258 slots×8 B) ≈ 40 MB total, but the
                // live set is < 1 MB. A working collector holds ~a couple semispaces
                // bounded by gc.max (8 MB). Bound generously at 8× max (64 MB) to
                // absorb TLAB slack + the two-semispace working set + big-object
                // headroom, while still catching a leak that grows with
                // total-allocated (which climbs unbounded as rounds increase — under
                // FREE it already hit 42 MB with only 1 GC; with many GCs it would be
                // hundreds of MB). Require several GCs (else the bound is meaningless
                // and reuse — which only helps from the 2nd GC — isn't exercised).
                assert!(gcs >= 3,
                    "only {} GC(s) fired — churn/threshold not driving enough collections", gcs);
                // The generations are bounded by gc.max whatever the number of rounds;
                // 4x leaves room for TLAB slack and commit granularity.
                let bound = 4 * max_heap;
                assert!(
                    growth <= bound,
                    "committed-to-OS grew {} MB across {} GCs (live set < 1 MB) — \
                     expected <= {} MB. The collector is not returning memory to the \
                     OS: committed tracks TOTAL-ALLOCATED, not LIVE.",
                    growth / (1024 * 1024), gcs, bound / (1024 * 1024),
                );
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                panic!("gc-rss-consistency DEADLOCKED (no result in 120s)");
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("gc-rss-consistency worker panicked before returning a result");
            }
        }
    }

    #[test]
    fn test_gc_while_child_runs() { run_guarded("gcWhileChildRuns"); }

    #[test]
    fn test_gc_while_pipe_is_full() { run_guarded("gcWhilePipeIsFull"); }

    #[test]
    #[cfg(target_os = "linux")]
    fn test_stream_errors() {
        let mut jvm = JVM::mock("tests/classes/", vec![], true).unwrap();
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[]).unwrap();
        let errors = jvm.call_and_resolve_method("TestGcConcurrency", "streamErrors", "()Ljava/lang/String;", &[]).unwrap();
        let no_space = "java.io.IOException: No space left on device; ".repeat(4);
        let bounds = "java.lang.IndexOutOfBoundsException; ".repeat(2);
        let closed = "java.io.IOException: Stream Closed; ".repeat(3);
        assert_eq!(jvm.java_string_value(errors.as_ref()).unwrap(), format!("{no_space}{bounds}java.lang.NullPointerException; {closed}"));
    }

    /// A thread that waits in the kernel while it counts as running Java keeps every
    /// collection waiting: such calls go through `blocking_native`.
    #[test]
    fn test_blocking_calls() {
        const CALLS: [&str; 24] = ["waitpid", "waitid", "read", "pread", "readv", "write", "pwrite", "writev", "accept", "accept4", "connect", "poll", "select",
            "epoll_wait", "fsync", "fdatasync", "recv", "recvfrom", "send", "sendto", "sendfile", "getaddrinfo", "open", "close"];
        fn check(dir: &std::path::Path, bad: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() { check(&path, bad); continue; }
                let text = std::fs::read_to_string(&path).unwrap();
                let lines: Vec<&str> = text.lines().collect();
                for (i, line) in lines.iter().enumerate() {
                    let is_send_file = line.contains("restartable(|| unsafe { libc::sendfile(");
                    let calls = CALLS.iter().any(|c| line.contains(&format!("libc::{c}("))) && !is_send_file || line.contains("|| send_file(");
                    // `sockaddr_op`, `transfer` and `unix_call(true, ..)` call what they get that way.
                    let is_safe = line.contains("jt.transfer(") || line.contains("jt.unix_call(true,") || lines[i.saturating_sub(1)..=i].iter().any(|l| l.contains("blocking_native(")) || line.contains("sockaddr_op(") || line.trim_start().starts_with("//");
                    if calls && !is_safe { bad.push(format!("{}:{}: {}", path.display(), i + 1, line.trim())); }
                }
            }
        }
        let mut bad = vec![];
        check(std::path::Path::new("src/native"), &mut bad);
        assert!(bad.is_empty(), "not through blocking_native:\n{}", bad.join("\n"));
    }
}
