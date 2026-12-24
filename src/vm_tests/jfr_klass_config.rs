//! JFR per-class metadata (type id + EventConfiguration oop) lives ON the
//! ClassFile, NOT in a global oop-address-keyed side table. This test proves the
//! consequence that matters for a moving/copying GC: the EventConfiguration oop
//! stored on a class is a GC ROOT (Heap::collect_heap_roots scans
//! jfr_config_ref), so it is evacuated in lockstep with everything else — its
//! content survives a collection and the on-Klass slot is updated to the new
//! address.
//!
//! The old design kept this in `jfr_configuration_registry: HashMap<ju4, ju4>`
//! keyed by the Class-mirror ADDRESS and never rehashed on GC — a latent bug that
//! a copying collector turns fatal under semispace reuse (a stale key aliases a
//! different live class). This test would FAIL against that old design under GC.

#[cfg(test)]
mod tests {
    use crate::runtime::jvm::{JVM, vm, vm_mut};
    use crate::utils::ju4;

    /// Store an oop as a class's JFR config, force real GCs while churning the
    /// heap, then read it back and confirm the CONTENT survived (the slot was
    /// rooted + forwarded). Mirrors what jdk.jfr.internal.JVM.setConfiguration /
    /// getConfiguration do, minus the JFR Java stack (which would test unrelated
    /// machinery). Runs on a 64MB-stack thread like the other GC tests.
    #[test]
    fn test_jfr_config_survives_gc() {
        let (tx, rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let handle = std::thread::Builder::new()
            .name("jfr-config-gc".into())
            .stack_size(64 * 1024 * 1024)
            .spawn(move || {
                let r = run();
                let _ = tx.send(r);
            })
            .expect("spawn");
        match rx.recv_timeout(std::time::Duration::from_secs(60)) {
            Ok(res) => {
                let _ = handle.join();
                res.unwrap();
            }
            Err(_) => panic!("test_jfr_config_survives_gc timed out / worker died"),
        }
    }

    fn run() -> Result<(), String> {
        let mut jvm = JVM::mock("tests/classes/", vec![], true).map_err(|e| format!("mock: {e:?}"))?;
        // Crank GC frequency so the churn below forces several collections.
        vm!(jvm, heap).gc.threshold = 256 * 1024;

        // A distinctive payload so a survived-but-corrupted read is caught.
        let payload = "jfr-config-payload-\u{2764}-1234567890";
        let cfg_ref: ju4 = {
            let loader = vm_mut!(jvm, class_loader);
            vm!(jvm, heap).alloc_string(loader, payload).map_err(|e| format!("alloc_string: {e:?}"))?
        };

        // Store it as java/lang/Object's JFR config (any loaded class works; the
        // point is the on-Klass slot, not which class). get_mut ensures it's
        // loaded, returns a stable ClassFile ptr.
        {
            let class = vm!(jvm, class_loader).get("java/lang/Object").map_err(|e| format!("get Object: {e:?}"))?;
            class.jfr_set_config(cfg_ref);
        }

        // Sanity: reads back pre-GC.
        let pre = vm!(jvm, class_loader).get("java/lang/Object").unwrap().jfr_get_config();
        if pre != cfg_ref {
            return Err(format!("pre-GC read mismatch: {pre:#x} != {cfg_ref:#x}"));
        }

        // Churn the heap on a real Java thread so allocation polls trigger STW
        // copying collections. TestGcConcurrency has a churn method; reuse the
        // deterministic evac fixture which allocates + System.gc()s.
        jvm.push_frame_from_class("TestInteger", "istore", "()V", &[])
            .map_err(|e| format!("push_frame: {e:?}"))?;
        let churn = jvm.call_and_resolve_method(
            "TestGcConcurrency", "testGcDeterministicEvac", "()I", &[],
        ).map_err(|e| format!("churn call: {e:?}"))?;
        // The churn method's own return isn't what we're testing; just ensure it
        // ran (it forces multiple System.gc()s internally).
        let _ = churn;

        // After GC(s): the on-Klass slot must have been forwarded to the config's
        // new address, and the string content must be intact.
        let post = vm!(jvm, class_loader).get("java/lang/Object").unwrap().jfr_get_config();
        if post == 0 {
            return Err("post-GC config is 0 — the on-Klass root was not scanned".into());
        }
        let got = vm!(jvm, heap).get_string(post).map_err(|e| format!("get_string(post={post:#x}): {e:?}"))?;
        if got != payload {
            return Err(format!("post-GC config corrupted: got {got:?} != {payload:?} (slot not rooted/forwarded)"));
        }
        Ok(())
    }
}
