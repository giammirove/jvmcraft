# jcstress corpus runner (concurrency / JMM conformance)

Runs the **real** [openjdk/jcstress](https://github.com/openjdk/jcstress) sample
test corpus on JVMCraft. jcstress-core itself can't boot here (forks a JVM per
test via ProcessBuilder, uses CPU affinity + annotation-generated runners), so
this drives the test *classes* with a thin reflective runner instead.

Unlike Mauve this is **not oracle-diffed** — a concurrency test's output is a
distribution, not a value. It is a BUG FINDER: a test FAILs only on a
**FORBIDDEN** outcome (a result the JMM forbids — a real memory-model / atomicity
violation), a **HANG** (deadlock), or a **CRASH** (thrown/segv). Anything the
JMM allows (incl. "interesting" reorderings) is reported, not failed.

## Contents
- `JcsRunner.java` — reflective driver. Discovers nested `@JCStressTest` classes,
  runs each test's N `@Actor` methods on their own threads over a fresh
  state+result per iteration, runs an optional `@Arbiter` after join, formats the
  Result, and checks it against the `@Outcome(expect=...)` verdicts. SKIPs shapes
  it doesn't model (`@Signal` termination tests, multi-arg external-state actors).
- `stubs/` — RUNTIME-retained annotation stubs (`@JCStressTest/@State/@Actor/
  @Outcome/@Arbiter/...`) and the hand-written `*_Result` POJOs (jcstress
  generates these at build time from a letter-per-field naming convention:
  `II_Result` = two ints `r1,r2`; `ZL_Result` = boolean+Object; etc.).

## How to run
```bash
# 1. fetch the samples (once):
#    curl the jcstress-samples tree from GitHub into a package dir, e.g. /tmp/jcs.
# 2. compile stubs + result POJOs + samples + runner into tests/classes:
JHOME=$PWD/runtime/openjdk-25
$JHOME/bin/javac -cp tests/classes -d tests/classes \
   scripts/jcstress/stubs/org/openjdk/jcstress/**/*.java scripts/jcstress/JcsRunner.java
$JHOME/bin/javac -cp tests/classes -d tests/classes <sample>.java   # per-file
# 3. run one test file (all nested tests inside it) under copygc:
./target/release/jvmcraft -cp tests/classes JcsRunner <fully.qualified.SampleClass> 8000
```

## Findings so far
- **volatile was not sequentially consistent** (Release/Acquire, not SeqCst) —
  found via `Mutex_02_DekkerAlgorithm` producing the FORBIDDEN "1,1" mutual-
  exclusion failure. Fixed (commit 5f342c4): volatile store/load are now SeqCst
  (JMM §17.4; HotSpot emits StoreLoad after every volatile store).
- 130+ nested tests pass; the rest SKIP (unmodeled shapes) — see the tally in the
  session notes.
