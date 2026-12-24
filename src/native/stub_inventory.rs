//! Inventory of `// STUB(category): rationale` tags across the native
//! dispatch sources. The single test here scans `native_args.rs` and
//! `native_dispatcher.rs`, parses every STUB tag, groups them by
//! category, and prints a table when run with `--nocapture`.
//!
//!   cargo test --release stub_inventory -- --nocapture
//!
//! The test also enforces that every STUB tag is well-formed
//! (recognised category, non-empty rationale) so a typo doesn't slip
//! through. Categories: see the file-level comment in `native_args.rs`.

#![cfg(test)]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

const SOURCES: &[&str] = &[
    "src/native/native_args.rs",
    "src/native/native_dispatcher.rs",
];

const VALID_CATEGORIES: &[&str] = &[
    "jfr",      // Flight Recorder
    "jni",      // JNI surface
    "partial",  // Implemented but not byte-equivalent to HotSpot
    "notimpl",  // Pure no-op placeholder
];

#[derive(Debug)]
struct Stub {
    file: String,
    line: usize,
    category: String,
    rationale: String,
}

fn parse_stubs(path: &Path) -> Vec<Stub> {
    let content = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("read {}: {}", path.display(), e));
    let mut out = vec![];
    for (idx, line) in content.lines().enumerate() {
        let trimmed = line.trim_start();
        // Match the prefix `// STUB(<cat>):` exactly.
        let prefix = "// STUB(";
        if !trimmed.starts_with(prefix) {
            continue;
        }
        let after = &trimmed[prefix.len()..];
        let close = match after.find("):") {
            Some(p) => p,
            None => panic!(
                "{}:{}: malformed STUB tag (missing `):`): {}",
                path.display(), idx + 1, trimmed),
        };
        let category = after[..close].to_string();
        let rationale = after[close + 2..].trim().to_string();
        if rationale.is_empty() {
            panic!("{}:{}: STUB({}) has empty rationale",
                path.display(), idx + 1, category);
        }
        out.push(Stub {
            file: path.display().to_string(),
            line: idx + 1,
            category,
            rationale,
        });
    }
    out
}

#[test]
fn stub_inventory() {
    let mut all: Vec<Stub> = vec![];
    for src in SOURCES {
        all.extend(parse_stubs(Path::new(src)));
    }

    // Validate every category.
    let invalid: Vec<&Stub> = all.iter()
        .filter(|s| !VALID_CATEGORIES.contains(&s.category.as_str()))
        .collect();
    assert!(invalid.is_empty(),
        "Unrecognised STUB categories: {:?}\nValid: {:?}",
        invalid.iter().map(|s| (&s.category, &s.file, s.line)).collect::<Vec<_>>(),
        VALID_CATEGORIES);

    // Group by category for the report.
    let mut by_cat: BTreeMap<&str, Vec<&Stub>> = BTreeMap::new();
    for s in &all {
        by_cat.entry(s.category.as_str()).or_default().push(s);
    }

    // Print the table — visible with `cargo test stub_inventory -- --nocapture`.
    println!();
    println!("┌─────────── stub inventory ───────────┐");
    println!("│ Total stub tags: {:>4}                │", all.len());
    println!("├──────────────────────────────────────┤");
    for cat in VALID_CATEGORIES {
        let count = by_cat.get(cat).map(|v| v.len()).unwrap_or(0);
        println!("│ {:<10} {:>4}                        │", cat, count);
    }
    println!("└──────────────────────────────────────┘");

    if std::env::var("STUB_INVENTORY_VERBOSE").is_ok() {
        for cat in VALID_CATEGORIES {
            if let Some(stubs) = by_cat.get(cat) {
                println!("\n  ── {} ────────────", cat);
                for s in stubs {
                    println!("    {}:{}  {}",
                        s.file, s.line, s.rationale.chars().take(80).collect::<String>());
                }
            }
        }
    }

    // Floor: at least 4 stub tags exist (sanity check that the parser
    // is wired up). If this fails, the parser regex changed or the
    // tagged stubs got removed without bumping this floor.
    assert!(all.len() >= 4,
        "Expected at least 4 STUB tags, found {} — parser may be broken \
         or stubs were silently removed.", all.len());
}
