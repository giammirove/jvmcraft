#!/bin/bash
# outcheck.sh [BIN] — run every bench.py benchmark on jvmcraft and on HotSpot
# -Xint, both on JDK 25, and compare their output (timings masked) and exit code. VM_OPTIONS=-Xint
# turns the compilers off, and VM_OPTIONS=-Xcomp compiles everything.
# TestVmExit covers the VM exit sequence, TestC1Calls calls, exceptions and
# locks, TestC1Osr loops that switch to compiled code, TestC1Dependencies
# classes that prove compiled code wrong, TestC1Inlining methods inside others,
# TestC1Math intrinsics, TestC1Sync locks of inlined methods,
# TestC1MethodHandles and TestC1CallSites call through handles and changing call sites,
# TestC1Optimizations what value numbering and dropped checks can get wrong,
# TestC1Intrinsics methods that C1 has instructions for, TestC1Receivers calls
# with one possible receiver, TestC2Copy copies of arrays, TestC2Loops loops that are taken apart, TestC2SubtypeChecks instances,
# TestCompactObjects objects of all sizes in memory that is used again, TestC2Access checks of an index and copies of a few elements, TestC2Numbers methods of numbers that are instructions, TestC2Vectors loops with vectors, TestC2Escape objects that aren't there, TestBoxesAndLoops boxes that aren't there and loops that are split or gone, TestArrayLoops equality and hashes of arrays, TestSorting sorted arrays, TestFloatChoices floats that conditions choose, TestSameReadsInVectors loops that read one place again and again, TestBranchesInVectors loops with branches that choose values or that the counter decides, TestMergedStores neighbouring elements that are stored at once, TestLoadsPastAllocations reads of an object behind the allocation of others, TestStoresInLoops fields that loops store to in each iteration, TestShortLoops loops of a few iterations with vectors, TestChecksInLoops checks of arrays from before a loop, TestNewObjectStores references in objects that were just made, TestC2Locks locks that aren't needed, TestC2OsrMonitor a lock held at an OSR entry, TestC1Exceptions the ways from one call to several handlers,
# TestClassLoaders which loader has a class and what each one finds, TestThreadDumps stacks of other threads, TestImplicitNulls nulls that an access finds by itself, TestUnlinkedCallSites invokedynamic that compiled code links,
# TestReturnNarrow results too wide for the type that a method declares.
# java/lang/invoke/TestBasicInvokers is in the package of what it tests (tests/patched).
# Prints SAME/DIFF per benchmark; exit status 1 if any differs. The benchmarks
# run OUTCHECK_JOBS (6) at a time: only their output matters here.
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${1:-$ROOT/target/release/jvmcraft}"
CLASS_DIR="$ROOT/tests/classes"
BENCH_DIR="$ROOT/local/benchmarks/classes"
PATCH_DIR="$ROOT/tests/patched"
export JMODS="$ROOT/runtime/java_modules-25" JHOME="$ROOT/runtime/openjdk-25"
OUT="$(mktemp -d)"
mask() { sed -E 's/[0-9]+(\.[0-9]+)? ?(ms|ns|us|s)\b/<T>/g; s/[0-9]+(\.[0-9]+)?x\b/<R>/g'; }
check() {
  local B=$1 classes=$CLASS_DIR name=${1##*/} hotspot=(-cp "$CLASS_DIR")
  case "$B" in
    */*) classes=$PATCH_DIR; hotspot=(--patch-module "java.base=$PATCH_DIR");;
    Bench*) classes=$BENCH_DIR; hotspot=(-cp "$BENCH_DIR");;
  esac
  "$JHOME/bin/java" -XX:+UseCompactObjectHeaders -Xint "${hotspot[@]}" "$B" 2>/dev/null > "$OUT/$name.hs.raw"; local hs=$?
  # shellcheck disable=SC2086
  timeout "${OUTCHECK_TIMEOUT:-300}" "$BIN" ${VM_OPTIONS:-} -cp "$classes" "$B" 2>/dev/null > "$OUT/$name.jc.raw"; local jc=$?
  mask < "$OUT/$name.hs.raw" > "$OUT/$name.hs"; mask < "$OUT/$name.jc.raw" > "$OUT/$name.jc"
  if cmp -s "$OUT/$name.hs" "$OUT/$name.jc" && [ -s "$OUT/$name.hs" ] && [ $hs = $jc ]; then
    echo "SAME $B ($(wc -l < "$OUT/$name.hs") lines)"
  else
    echo "DIFF $B (exit $jc, HotSpot $hs):"; diff "$OUT/$name.hs" "$OUT/$name.jc" | head -10
  fi
}
BENCHES="BenchSimple BenchReal BenchHashProfile BenchSum BenchWorldGen BenchField BenchCast BenchStrKey BenchEntity BenchCalls BenchRistretto BenchRistrettoGc TestVmExit TestSwitchCasesOverTime TestC1Calls TestC1Osr TestC1Dependencies TestC1Inlining TestC1Math TestC1Sync TestC1MethodHandles TestC1CallSites TestC1Optimizations TestC1Intrinsics TestC2Copy TestC2Access TestC2Numbers TestC2Loops TestC2Vectors TestC2Escape TestBoxesAndLoops TestArrayLoops TestSorting TestLoadsPastAllocations TestStackLimits TestMergedStores TestBranchesInVectors TestSameReadsInVectors TestFloatChoices TestStoresInLoops TestShortLoops TestChecksInLoops TestNewObjectStores TestC2Locks TestC2OsrMonitor TestC2SubtypeChecks TestC2Arguments TestC1Receivers TestC1Exceptions TestC1CallLinking TestStackWalker TestStackTraces TestPackedArrays TestFieldLayout TestCompactObjects TestReturnNarrow java/lang/invoke/TestBasicInvokers TestNetworkInterface TestClassLoaders TestThreadDumps TestImplicitNulls TestUnlinkedCallSites"
for B in $BENCHES; do
  case "$B" in
    */*) dir=$PATCH_DIR; sources=$dir; options=(--patch-module "java.base=$PATCH_DIR");;
    Bench*) dir=$BENCH_DIR; sources=$ROOT/benchmarks/java; options=(--release 23 -sourcepath "$ROOT/benchmarks/java");;
    *) dir=$CLASS_DIR; sources=$dir; options=(--release 25);;
  esac
  if [ ! -f "$dir/$B.class" ] || [ "$sources/$B.java" -nt "$dir/$B.class" ]; then
    "$JHOME/bin/javac" "${options[@]}" "$sources/$B.java" -d "$dir"
  fi
done
for B in $BENCHES; do
  while [ "$(jobs -rp | wc -l)" -ge "${OUTCHECK_JOBS:-6}" ]; do wait -n; done
  check "$B" > "$OUT/${B##*/}.res" &
done
wait
rc=0
for B in $BENCHES; do cat "$OUT/${B##*/}.res"; grep -q '^SAME' "$OUT/${B##*/}.res" || rc=1; done
rm -rf "$OUT"
exit $rc
