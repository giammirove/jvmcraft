#!/bin/bash
# setup-tests.sh — build every test artifact `cargo test` needs, from a fresh
# clone. Run once after cloning (and re-run after adding test .java files).
#
#   scripts/setup-tests.sh            # everything
#   scripts/setup-tests.sh --no-gpl   # skip GPL-licensed suites (TCK, JUC, jcstress)
#
# LICENSING — why these suites are fetched at setup time instead of vendored:
# the JSR-166 TCK, the jtreg JUC tests, and the jcstress sample sources in
# openjdk-src are the work of others, and large. This script downloads and compiles
# them into gitignored paths (tests/classes ignores *.class; the fetched
# .java sources land in gitignored dirs too).
#
# What each stage provides:
#   1. main-suite tests: compile tracked tests/classes/*.java and programs/, and the native
#      libraries of the JNI tests (tests/native, tests/native_jni_test)
#   2. jcstress samples (67 opt-in tests)                  → from openjdk/jcstress GitHub
#   3. scripts/setup-jdk-tests.sh: JUnit, Hamcrest and TestNG, OpenJDK java/lang/invoke + records
#      tests, the JSR-166 TCK (`cargo test tck::`), jtreg JUC tests (`cargo test juc`), and what
#      MauveRunner runs of Mauve (all of it: make mauve)
#
# NO CLASS FILES ARE COMMITTED: the repo carries only .java sources; everything under tests/classes is built here.
set -euo pipefail
cd "$(dirname "$0")/.."

JHOME="${JHOME:-$PWD/runtime/openjdk-25}"
JAVAC="$JHOME/bin/javac"
[ -x "$JAVAC" ] || { echo "javac not found at $JAVAC"; exit 1; }

NO_GPL=0
[ "${1:-}" = "--no-gpl" ] && NO_GPL=1

JCSTRESS_RAW="https://raw.githubusercontent.com/openjdk/jcstress/master"

fetch() { # fetch <url> <dest>
    mkdir -p "$(dirname "$2")"
    curl -fsSL "$1" -o "$2"
}

# ── 1. Main suite: compile the tracked test sources ─────────────────────────
# A few TestMc*/TestJna* files reference Minecraft's bundled classes (JNA,
# joptsimple, ...) and only compile when the Minecraft jars are present (see
# README "Minecraft" — built locally from Mojang's server.jar, never committed).
# run_minecraft.sh gets it, and it unpacks its jars when it starts;
# append them so those fixtures compile. Compile per-file so they don't
# block the rest on a fresh clone.
echo "== [1/3] main-suite tests (tests/classes)"
CP="tests/classes"
SERVER=local/minecraft/server
[ -d $SERVER/libraries ] && CP="$CP:$(find $SERVER/versions $SERVER/libraries -name '*.jar' | paste -sd: -)"
FAILED=""
for f in tests/classes/*.java tests/classes/programs/*.java; do
    [ -f "$f" ] || continue
    # For Java 23, so that both JDKs load them; some use what --release hides.
    "$JAVAC" --release 23 -cp "$CP:$(dirname "$f")" -d "$(dirname "$f")" -nowarn "$f" 2>/dev/null \
        || "$JAVAC" -cp "$CP:$(dirname "$f")" -d "$(dirname "$f")" -nowarn "$f" 2>/dev/null \
        || FAILED="$FAILED $(basename "$f")"
done
"$JAVAC" --release 23 -d tests/classes/programs tests/classes/programs/print/*.java
[ -n "$FAILED" ] && echo "  skipped (need the libraries of Minecraft: scripts/setup-minecraft-tests.sh):$FAILED"

JHOME="$JHOME" scripts/setup-jni-tests.sh

if [ "$NO_GPL" = "1" ]; then
    echo "== --no-gpl: skipping OpenJDK tests / TCK / JUC / jcstress (GPLv2 sources)"
    exit 0
fi

# ── 2. jcstress samples (GPLv2 — fetched, never committed) ──────────────────
echo "== [2/3] jcstress samples"
# Runtime-retained annotation stubs + result POJOs are OURS (tracked in
# scripts/jcstress/stubs). Only the sample tests come from openjdk/jcstress.
"$JAVAC" -cp tests/classes -d tests/classes \
    $(find scripts/jcstress/stubs -name "*.java") scripts/jcstress/JcsRunner.java
JCS_DIR="local/trash/jcstress-src"
mkdir -p "$JCS_DIR"
JCS_BASE="jcstress-samples/src/main/java/org/openjdk/jcstress/samples"
JCS_LIST="$JCS_DIR/.list"
if [ ! -f "$JCS_LIST" ]; then
    for sub in api jmm/basic jmm/advanced primitives/lazy primitives/lazy/shared primitives/library \
               primitives/mutex primitives/rmw primitives/singletons primitives/singletons/shared \
               problems/classic problems/racecondition problems/wordtearing; do
        curl -fsSL "https://api.github.com/repos/openjdk/jcstress/contents/$JCS_BASE/$sub" 2>/dev/null \
            | grep -oE '"path": *"[^"]+\.java"' | sed -E 's/.*"([^"]+)"/\1/' >> "$JCS_LIST" || true
    done
fi
while read -r p; do
    rel="${p#"$JCS_BASE/"}"
    [ -f "$JCS_DIR/$rel" ] || fetch "$JCSTRESS_RAW/$p" "$JCS_DIR/$rel" || echo "  (skip $rel)"
done < "$JCS_LIST"
find "$JCS_DIR" -name "*.java" -print0 | \
    xargs -0 "$JAVAC" -cp tests/classes -d tests/classes -nowarn || true

# ── 3. OpenJDK's tests and a selection of Mauve (GPLv2 — fetched) ───────────
echo "== [3/3] OpenJDK invoke/records tests, JSR-166 TCK, java/util/concurrent"
scripts/setup-jdk-tests.sh

echo
echo "Done: make test. jcstress: cargo test --release jcstress -- --ignored"
