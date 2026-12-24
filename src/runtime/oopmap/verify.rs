//! StackMapTable verifier for GenerateOopMap — the exhaustive, offline
//! correctness gate for our precise interpreter oop maps.
//!
//! Every class file (Java 7+) carries a `StackMapTable`: the JVM verifier's
//! AUTHORITATIVE record of which local/stack slots are references vs primitives
//! at each basic-block boundary. HotSpot's own verifier consumes it. We compare
//! our `GenerateOopMap` (`interp::analyze` / `oop_map_at`) against it at every
//! StackMapTable bci. Any disagreement is a bug in OUR analyzer, named to
//! class + method + bci + slot — so a whole class of "missed root → wild-ref
//! SEGV three method-calls later" bugs is found DETERMINISTICALLY and OFFLINE,
//! before any GC runs, instead of one crash at a time.
//!
//! This is NOT a divergence from HotSpot: production root-finding is unchanged
//! (still GenerateOopMap). This mirrors HotSpot's own debug oop-map / stack
//! verification. It only READS the StackMapTable the verifier already produced.
//!
//! Two mismatch kinds:
//!   - UNDER (missed root): StackMapTable says a slot is a Ref, our map omits it.
//!     FATAL for a moving GC — the live ref isn't evacuated / its slot isn't
//!     updated → dangling/stale after collection.
//!   - OVER (false root): our map marks a slot a ref, StackMapTable says Prim.
//!     FATAL for a moving GC — the evacuator follows a primitive as a pointer.

use crate::class_loader::class_file::ClassFile;
use crate::class_loader::methods::MethodInfo;
use crate::class_loader::attributes::SlotKind;
use super::cp_adapter::{analyze_method, ClassFileCp};

/// One slot-level disagreement between our oop map and the StackMapTable.
#[derive(Debug, Clone)]
pub struct Mismatch {
    pub class: String,
    pub method: String,
    pub descriptor: String,
    pub bci: usize,
    /// "local" or "stack".
    pub region: &'static str,
    pub slot: usize,
    /// true = we called it a ref but the StackMapTable says primitive (OVER);
    /// false = the StackMapTable says ref but we omitted it (UNDER / missed root).
    pub over: bool,
}

impl Mismatch {
    pub fn describe(&self) -> String {
        let kind = if self.over { "OVER  (we say REF, verifier says PRIM → evacuator follows a primitive)" }
                   else        { "UNDER (verifier says REF, we omit → missed root, stale after GC)" };
        format!("  {}.{}{} bci={} {}#{} : {}",
            self.class, self.method, self.descriptor, self.bci, self.region, self.slot, kind)
    }
}

/// Verify one method's oop map against its StackMapTable. Returns the list of
/// slot-level mismatches (empty = our map agrees with the verifier everywhere a
/// frame is present). Methods with no code or no StackMapTable (no branches)
/// yield no mismatches — there's no boundary to check beyond entry.
pub fn verify_method(class: &ClassFile, method: &MethodInfo) -> Vec<Mismatch> {
    let mut out = Vec::new();
    let Some(code_attr) = method.get_code() else { return out };
    let Some(frames) = code_attr.stackmap_frames(method.is_static(), method.get_descriptor()) else { return out };
    let code = code_attr.get_code_vec();
    let Some(analysis) = analyze_method(class, method) else { return out };
    let cp = ClassFileCp { class };

    for frame in &frames {
        // Our precise map at this basic-block boundary.
        let Some(map) = analysis.oop_map_at(code, frame.bci, &cp) else {
            // Unreachable per our analyzer but the verifier has a frame here →
            // that itself is a bug (a reachable block we think is dead). Report
            // it as an UNDER on every ref the verifier lists.
            for (i, k) in frame.locals.iter().enumerate() {
                if *k == SlotKind::Ref {
                    out.push(mk(class, method, frame.bci, "local", i, false));
                }
            }
            for (i, k) in frame.stack.iter().enumerate() {
                if *k == SlotKind::Ref {
                    out.push(mk(class, method, frame.bci, "stack", i, false));
                }
            }
            continue;
        };
        let local_ref: std::collections::HashSet<usize> = map.local_refs.iter().copied().collect();
        let stack_ref: std::collections::HashSet<usize> = map.stack_refs.iter().copied().collect();

        // Locals: only UNDER is a sound signal. The StackMapTable is not a pure
        // type map — javac/the verifier CHOP dead locals at merge points (a slot
        // not live at this boundary is listed as `top`/omitted even if a
        // predecessor left a ref there). Our GenerateOopMap (1:1 HotSpot) does NOT
        // chop dead locals; it keeps the type. So "we say REF, verifier says
        // Prim/Top" on a local is the SAFE over-approximation of a DEAD slot that
        // HotSpot also produces — NOT a bug (a moving GC evacuating a dead-but-
        // valid ref is harmless: it's still a real object, just unused). Only the
        // reverse — verifier says a local is a live REF and we OMIT it — is a
        // missed root. So we flag UNDER on locals, never OVER.
        for (i, k) in frame.locals.iter().enumerate() {
            if *k == SlotKind::Ref && !local_ref.contains(&i) {
                out.push(mk(class, method, frame.bci, "local", i, false));
            }
        }

        // Stack: the verifier's stack list is exactly the live operand stack at
        // this boundary. Compare slot-by-slot over the union of heights.
        let h = frame.stack.len().max(map.stack_height);
        for i in 0..h {
            let verifier_ref = frame.stack.get(i).map(|k| *k == SlotKind::Ref).unwrap_or(false);
            let we_ref = stack_ref.contains(&i);
            if verifier_ref && !we_ref {
                out.push(mk(class, method, frame.bci, "stack", i, false));
            } else if !verifier_ref && we_ref {
                out.push(mk(class, method, frame.bci, "stack", i, true));
            }
        }
    }
    out
}

fn mk(class: &ClassFile, method: &MethodInfo, bci: usize, region: &'static str, slot: usize, over: bool) -> Mismatch {
    Mismatch {
        class: class.get_name().to_string(),
        method: method.get_name().to_string(),
        descriptor: method.get_descriptor().to_string(),
        bci, region, slot, over,
    }
}

/// Verify every concrete method of `class`. Convenience for batch sweeps.
pub fn verify_class(class: &ClassFile) -> Vec<Mismatch> {
    let mut out = Vec::new();
    for m in class.get_methods() {
        out.extend(verify_method(class, m));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Recursively collect every `.class` file under `dir`.
    fn class_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() { class_files(&p, out); }
            else if p.extension().map(|x| x == "class").unwrap_or(false) { out.push(p); }
        }
    }

    /// BATCH OOP-MAP VERIFIER (offline, exhaustive). Walks every `.class` file in
    /// the JDK modules + the Minecraft server classes, parses each (no class init
    /// — verifier only needs CP + code + StackMapTable), runs our GenerateOopMap,
    /// and diffs against the class's StackMapTable at every basic-block boundary.
    ///
    /// Prints a ranked report: total mismatches, split UNDER (missed root) vs OVER
    /// (false root), grouped by method, so every static oop-map analyzer bug is
    /// named at once instead of discovered one crash at a time.
    ///
    /// Ignored by default (heavy: ~58k classes, minutes). Run explicitly:
    ///   cargo test oopmap::verify::tests::sweep_all_classes -- --ignored --nocapture
    /// SELF-TEST: on our own known-good TestOopMap fixture, the verifier must
    /// report ZERO mismatches. If it doesn't, the verifier's StackMapTable
    /// reconstruction or comparison is buggy — not our oop maps. Guards the
    /// sweep's trustworthiness.
    #[test]
    fn verifier_selftest_on_good_fixture() {
        let class = ClassFile::parse("tests/classes/TestOopMap.class".to_string())
            .expect("parse TestOopMap.class — run `make`/javac");
        let ms = verify_class(&class);
        for m in &ms { eprintln!("{}", m.describe()); }
        assert!(ms.is_empty(),
            "verifier reported {} mismatch(es) on a known-good fixture — the \
             verifier itself is buggy (StackMapTable reconstruction/comparison)", ms.len());
    }

    /// Debug one method: dump, per StackMapTable frame, the verifier's ref slots
    /// vs our oop map. Set VERIFY_CLASS / VERIFY_METHOD env to target it.
    #[test]
    #[ignore]
    fn debug_one_method() {
        let cls = std::env::var("VERIFY_CLASS").unwrap_or_else(|_|
            "runtime/java_modules/java.base/java/util/concurrent/CompletableFuture.class".into());
        let meth = std::env::var("VERIFY_METHOD").unwrap_or_else(|_| "andTree".into());
        // Optional exact descriptor + explicit pc list (comma-sep) to disambiguate
        // overloaded methods and inspect a specific non-stackmap bci.
        let want_desc = std::env::var("VERIFY_DESC").ok();
        let want_pcs: Vec<usize> = std::env::var("VERIFY_PCS").ok()
            .map(|s| s.split(',').filter_map(|x| x.trim().parse().ok()).collect())
            .unwrap_or_default();
        let class = ClassFile::parse(cls).unwrap();
        for m in class.get_methods() {
            if m.get_name() != meth { continue; }
            if let Some(ref d) = want_desc { if m.get_descriptor() != d { continue; } }
            let code = m.get_code().unwrap();
            let analysis = analyze_method(&class, m).unwrap();
            let cp = ClassFileCp { class: &class };
            let bytes = code.get_code_vec();
            // Explicit-pc mode: print our map at each requested bci.
            if !want_pcs.is_empty() {
                eprintln!("== {}{} (static={}) ==", m.get_name(), m.get_descriptor(), m.is_static());
                for &pc in &want_pcs {
                    let ours = analysis.oop_map_at(bytes, pc, &cp);
                    eprintln!("pc={:4} ours={:?}", pc, ours.map(|o| (o.local_refs, o.stack_refs, o.stack_height)));
                }
                continue;
            }
            let Some(frames) = code.stackmap_frames(m.is_static(), m.get_descriptor()) else { eprintln!("no stackmap"); continue };
            for f in &frames {
                let vlocals: Vec<usize> = f.locals.iter().enumerate()
                    .filter(|(_, k)| **k == SlotKind::Ref).map(|(i, _)| i).collect();
                let vstack: Vec<usize> = f.stack.iter().enumerate()
                    .filter(|(_, k)| **k == SlotKind::Ref).map(|(i, _)| i).collect();
                let ours = analysis.oop_map_at(bytes, f.bci, &cp);
                eprintln!("bci={:4} verifier local_refs={:?} stack_refs={:?} | ours={:?}",
                    f.bci, vlocals, vstack,
                    ours.map(|o| (o.local_refs, o.stack_refs)));
            }
        }
    }

    #[test]
    #[ignore]
    fn sweep_all_classes() {
        let roots = ["runtime/java_modules", "local/minecraft/server_classes"];
        let mut files = Vec::new();
        for r in roots {
            class_files(std::path::Path::new(r), &mut files);
        }
        eprintln!("[VERIFY] scanning {} class files", files.len());

        let mut under: std::collections::BTreeMap<String, usize> = Default::default();
        let mut over: std::collections::BTreeMap<String, usize> = Default::default();
        let (mut n_under, mut n_over, mut n_classes, mut n_parse_fail) = (0usize, 0usize, 0usize, 0usize);

        // Parsing (and even verifying) some classes can `panic!`/`notimpl!` in
        // the CP parser; isolate each file so one bad class doesn't abort the
        // whole sweep. catch_unwind requires the closure be UnwindSafe — the
        // path is, and we only read.
        let prev_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {})); // silence per-file panic spam
        for f in &files {
            let path = f.to_string_lossy().to_string();
            let res = std::panic::catch_unwind(|| {
                let class = ClassFile::parse(path.clone()).ok()?;
                let mut ms = Vec::new();
                for m in class.get_methods() {
                    ms.extend(verify_method(&class, m));
                }
                Some(ms)
            });
            match res {
                Ok(Some(ms)) => {
                    n_classes += 1;
                    for mm in ms {
                        let key = format!("{}.{}{}", mm.class, mm.method, mm.descriptor);
                        if mm.over { *over.entry(key).or_default() += 1; n_over += 1; }
                        else       { *under.entry(key).or_default() += 1; n_under += 1; }
                    }
                }
                _ => { n_parse_fail += 1; }
            }
        }
        std::panic::set_hook(prev_hook);

        eprintln!("\n[VERIFY] {} classes OK, {} parse-failed", n_classes, n_parse_fail);
        eprintln!("[VERIFY] {} UNDER (missed-root) mismatches in {} methods",
            n_under, under.len());
        eprintln!("[VERIFY] {} OVER (false-root) mismatches in {} methods",
            n_over, over.len());

        let dump = |label: &str, m: &std::collections::BTreeMap<String, usize>| {
            if m.is_empty() { return; }
            let mut v: Vec<_> = m.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            eprintln!("\n=== {} (top 60 methods) ===", label);
            for (meth, cnt) in v.iter().take(60) {
                eprintln!("  {:5}  {}", cnt, meth);
            }
        };
        dump("UNDER — verifier says REF, our map omits (missed roots)", &under);
        dump("OVER — our map says REF, verifier says PRIM (false roots)", &over);

        // Rank the opcodes our interp1 fails to model (each kills reachability
        // for every method using it — the systematic root cause behind most
        // UNDER mismatches). This is the actual fix-list.
        crate::runtime::oopmap::interp::GOT_ERROR_OPCODES.with(|h| {
            let map = h.borrow();
            if map.is_empty() { return; }
            let mut v: Vec<_> = map.iter().collect();
            v.sort_by(|a, b| b.1.cmp(a.1));
            eprintln!("\n=== UNMODELED OPCODES (got_error → block killed) — the fix-list ===");
            for (op, cnt) in v {
                eprintln!("  {:6}  opcode {:#04x} ({})", cnt, op, op);
            }
        });

        eprintln!("\n[VERIFY] TOTAL: {} under + {} over = {}", n_under, n_over, n_under + n_over);

        // REGRESSION GATE. OVER (we mark a primitive a ref) is ALWAYS fatal for a
        // moving GC — must stay ZERO. UNDER (verifier lists a ref we omit) is
        // driven to a small baseline: the residue is exception-handler blocks for
        // dead try-with-resources close-paths that no execution reaches (javac
        // emits a StackMapTable frame; HotSpot's oop map for them is likewise
        // never consulted at a live safepoint). Any INCREASE means a new analyzer
        // gap — fail so it can't ship silently. Tighten these as the residue is
        // understood/eliminated.
        assert_eq!(n_over, 0,
            "GC oop-map OVER-approximation regression: {} slot(s) our map calls a \
             reference but the StackMapTable calls primitive — a moving GC would \
             follow a primitive as a pointer. See the OVER list above.", n_over);
        assert!(n_under <= 21,
            "GC oop-map UNDER-approximation regression: {} missed-root slot(s) (was \
             ≤21, all in unreachable try-with-resources handlers). A new gap → a \
             live ref the collector won't evacuate. See the UNDER list above.", n_under);
    }
}
