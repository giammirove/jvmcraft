# JVMCraft Development Guide

## Project Overview

A JVM in Rust: threaded interpreter, ports of HotSpot's C1 and C2 (x86-64 and WebAssembly), and a generational collector. It runs the class library of JDK 25 from class files in `runtime/java_modules-25/`. `scripts/setup-jdk.sh` makes that folder and `runtime/openjdk-25/`.

## Where Things Go

| Folder | What belongs there | In git |
|---|---|---|
| `src/` | the Rust sources | yes |
| `tests/*.rs` | tests that run a Java method in the finished program and on HotSpot, and compare; those that need internals are in `src/vm_tests/` | yes |
| `tests/classes/` | Java sources of the tests; compiled and downloaded ones are ignored | sources |
| `benchmarks/` | everything about benchmarks: scripts, `java/`, `report/`. | yes |
| `scripts/` | the other scripts that the repository needs, each listed in its README (never in `/tmp`, which is lost on reboot) | yes |
| `runtime/` | the JDKs and their class files | no |
| `local/` | all else that isn't committed: `minecraft/` (server in `minecraft/server/`), `benchmarks/`, `logs/`, scripts for one investigation | no |

Tests of others (OpenJDK, jcstress, Mauve) are downloaded by scripts and never committed.

## Running Tests

`make help` lists the targets. New commands for daily use belong in the `Makefile`.

```bash
# All tests, in 6 processes each; or some
make test
make test TEST=TestSlotExactInvoker::testExactInvoker

# The slower checks: compilers' unit tests, the same output as HotSpot, a build without compilers
make check

# Before a push, the checks that GitHub runs; coverage is the only debug build
make pre-push

# Random programs compared with HotSpot
python3 scripts/c1_fuzz.py BINARY EMPTY_DIR COUNT SEED

# Minecraft with a bot that joins and digs, on a copy of the world
scripts/mc_prof.sh $PWD/target/release/jvmcraft mytag

# Benchmarks
make bench ARGS=--help
```

`jvmcraft` has the options of `java`, and HotSpot's flags as in a debug build (`src/runtime/arguments.rs`). For the tests they are in `VM_OPTIONS`: `make test VM_OPTIONS=-Xint`. For a change in the interpreter, run them that way too. For one in the compilers or the collector, run them with these:

| Option | What it does |
|---|---|
| `-Xcomp` | compiles every method before its first run |
| `-XX:-TieredCompilation`, `-XX:TieredStopAtLevel=1` | C2 only; C1 only |
| `-XX:+DeoptimizeALot -XX:DeoptimizeALotInterval=N` | deoptimizes often |
| `-XX:+ScavengeALot`, `FullGCALot`, `ScavengeCompiledALot`, `ScavengeWaitsALot` | collects wherever it may (the last two aren't HotSpot's) |
| `-XX:+VerifyBeforeGC -XX:+VerifyAfterGC`, `-XX:+ZapUnusedHeapArea` | checks the heap at each collection; makes stale references crash |

The class library is found in `runtime/`, or where `JHOME` and `JMODS` say.

## Debugging Methodology

### Rule 1: Follow the Real JVM

The reference is HotSpot of JDK 25 (`runtime/openjdk-25/`). Its source is at `../jdk` (between 23 and 24: check details against the jdk25u sources). The Java sources of 25 are in `runtime/openjdk-25/lib/src.zip`. Every behavior must match HotSpot exactly.

- **Read the source**: `../jdk/src/java.base/share/classes/java/lang/invoke/` for MethodHandle machinery
- **Read HotSpot native**: `../jdk/src/hotspot/cpu/zero/methodHandles_zero.cpp` for interpreter dispatch
- **Read the bytecode**: `$JHOME/bin/javap -c -p path/to/Class.class` to see what bytecode the JVM executes
- **Read the JDK class**: `$JHOME/bin/javap -c -p runtime/java_modules-25/java.base/java/lang/invoke/SomeClass.class`

### Rule 2: MUST NOT Invent

- **DO NOT** create stubs that return dummy values
- **DO NOT** hack around failures with workarounds
- **DO NOT** intercept methods to skip their real behavior
- **DO NOT** add special-case code that wouldn't exist in HotSpot
- **DO** implement the same logic HotSpot uses
- **DO** fix the root cause, not the symptom

### Rule 3: Solve Every Failure

When a test fails, trace to the exact root cause and fix the underlying bug. Never suppress errors, never catch-and-ignore, never return placeholder values.

## Tracing

`src/runtime/debugger.rs`, an interactive debugger (`JVMCRAFT_BREAK`), is not part of the build at the moment.

### Bytecode Trace Filter

Set `JVMCRAFT_TRACE` to trace every bytecode instruction for matching classes (requires `RUST_LOG=debug`):

```bash
RUST_LOG=debug JVMCRAFT_TRACE=TestSlotExactInvoker cargo test test_name -- --nocapture 2>&1 | grep TRACE
```

Output format: `[TRACE] #<counter> <class>.<method> pc=<pc> | stack_top=[<values>]`

## How to Trace a Failure

### Step 1: Get the error context

```bash
cargo test test_name -- --nocapture 2>&1 | tail -30
```

### Step 2: Compare with HotSpot

Run the same class with `$JHOME/bin/java -Xint -cp DIR CLASS` and with `jvmcraft -cp DIR CLASS`, and find the first difference. Does it also happen without the compilers (`-Xint`)? The collector (`-XX:+ScavengeALot`)? `-XX:CompileOnly=Class.method` and `-XX:CompileCommand=exclude,Class.method` narrow it down to a method.

### Step 3: Add temporary eprintln traces

For tracing values across many instructions without interactive stepping:

```rust
eprintln!("[MY_TRACE] class={} method={} pc={}", classname, method, pc);
```

Run and grep:
```bash
cargo test test_name -- --nocapture 2>&1 | grep "MY_TRACE"
```

### Step 4: Check the bytecode

```bash
$JHOME/bin/javap -c -p tests/classes/TestSlotFoo.class
$JHOME/bin/javap -c -p runtime/java_modules-25/java.base/java/lang/invoke/SomeHolder.class
```

### Step 5: Read the OpenJDK source

Find the equivalent Java/C++ code in `../jdk` and understand what HotSpot does. Implement the same logic.

### Step 6: Remove all traces before committing

Never leave debug eprints in committed code.

## Architecture: Key Files

| File | Role |
|------|------|
| `src/runtime/jvm/mod.rs` | startup, the slow path of the interpreter, safe points, `gc_root` |
| `src/runtime/jvm/threaded.rs` | the threaded interpreter, one function per bytecode |
| `src/runtime/jvm/invoke.rs`, `frames.rs`, `stack_ops.rs` | calls, frames, operand stack |
| `src/runtime/jvm/synchronizer.rs`, `src/runtime/safepoint.rs` | locks; stopping all threads |
| `src/native/native_dispatcher.rs`, `native_args.rs`, `native_impl.rs` | native methods: table, arguments, code |
| `src/native/java/lang/invoke/` | method handles: `methodhandle.rs`, `methodhandlenatives.rs`, `varhandle.rs` |
| `src/runtime/jni.rs`, `nativelibs.rs` | JNI; native libraries |
| `src/class_loader/loader.rs` | class loading, method and field resolution |
| `src/runtime/heap.rs`, `src/runtime/copygc/` | objects and allocation; the collector |
| `src/runtime/types.rs` | `Slot`, object headers, field and array access |
| `src/compiler/` | C1 and C2 |

## Key Concepts

### MethodHandle Dispatch

As in HotSpot, the LambdaForms of the class library run as bytecode. None is replaced by Rust code.

- `MethodHandle.invokeExact`/`invoke` and VarHandle access modes: `invokehandle_linkage` links the call site once to an adapter and an appendix, `invokehandle_enter` pushes the appendix and enters the adapter.
- `invokeBasic`: `invoke_basic_intrinsic` enters the method in `form.vmentry`.
- `linkToStatic`/`linkToVirtual`/...: `link_to_intrinsic` takes the MemberName off the stack and enters its method; `link_to_core` is the general path.

### Garbage Collection

The collector moves objects. A reference in a Rust variable is stale after any point where a collection may happen (`may_collect()`: calls of Java code, blocking, class initialization).

- Keep it in `gc_root(..)` across such a point and read it again with `.get()`; `scratch_scope()` releases many at once.
- Allocation in a native doesn't collect.
- Blocking system calls go through `blocking_native`, and its closure must not touch objects or Java frames.

### Hidden Classes

`Lookup.defineClass0` creates hidden classes (e.g., `LambdaForm$MH/12345`). These are real class files parsed from byte arrays generated by `InvokerBytecodeGenerator`. They execute as normal bytecode.

## Common Pitfalls

- **Stack ordering**: receiver first (bottom), last argument on top. `pop_arguments` returns the slots in that order, with the receiver first if there is one.
- **Erased descriptors**: LambdaForm bytecode uses `(Ljava/lang/Object;...)Ljava/lang/Object;` — all types erased. The actual values on the stack are raw ints/refs.
- **Slots have no type**: `Slot` is a raw 64-bit value, whose type follows from the bytecode or descriptor. `long` and `double` take two slots.
- **Threaded handlers**: they must stay free of ordinary calls on their fast path, or every register is saved and the interpreter slows down.
