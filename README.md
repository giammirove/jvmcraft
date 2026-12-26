# JVMCraft

[![CI](https://github.com/giammirove/jvmcraft/actions/workflows/ci.yml/badge.svg)](https://github.com/giammirove/jvmcraft/actions/workflows/ci.yml)
[![Coverage](https://giammirove.github.io/jvmcraft/coverage/badges/flat.svg)](https://giammirove.github.io/jvmcraft/coverage/)

A JVM in Rust whose only aim is to run **Minecraft**. Server and client of 26.4.1 work: you can
create a world, join, dig and build. Other programs may run too, but what Minecraft doesn't need may be missing.

It has a threaded interpreter, ports of HotSpot's C1 and C2 compilers and a generational garbage
collector, about 67,000 lines of Rust. The class library is that of OpenJDK 25.

**1.2x the speed of HotSpot, with 30 % less peak memory** (geometric means of 98 tests, Linux x64,
both with their compilers; [all results](https://giammirove.github.io/jvmcraft/benchmarks/), also
[as Markdown](benchmarks/report/README.md)):

<picture><source media="(prefers-color-scheme: dark)" srcset="benchmarks/report/images/overview-dark.svg"><img alt="Speed by group of benchmarks" src="benchmarks/report/images/overview.svg"></picture>

> **Note:** This is a personal side project — my first big Rust project.
>
> **Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.**

## Install

For Linux x64, without root and without building (40 MB, with the class library of OpenJDK 25):

```bash
curl -fsSL https://giammirove.github.io/jvmcraft/install.sh | bash
```

It prints the path to give to your Minecraft [launcher](#client). The same command updates it. Or take the archive from the
[releases](https://github.com/giammirove/jvmcraft/releases) and unpack it anywhere.

## Build

You need `make`, `gcc`, `curl`, `unzip`, libffi (`libffi-dev` on Debian and Ubuntu) and Rust **nightly**. With [rustup](https://rustup.rs/):

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
rustup toolchain install nightly-2025-08-16
```

`rust-toolchain.toml` asks for that version, so your default one can stay as it is. Then:

```bash
make
javac -d target/hello tests/classes/programs/print/Print.java
make run ARGS="-cp target/hello print.Print"
```

The first `make run` also downloads OpenJDK 25, into `runtime/`; `make jdk` does only that.

## Minecraft

### Server

```bash
make minecraft        # the first time, also downloads the server and accepts its EULA
```

### Client

JVMCraft takes the place of Java in your launcher. Only JDK 25 is tested, with Minecraft 26.4.1 on Linux x64.

```bash
echo ~/.local/share/jvmcraft/jvmcraft   # the path for the launcher, if installed
echo $PWD/target/release/jvmcraft       # or if built, with `make && make jdk`
```

In [Prism Launcher](https://prismlauncher.org/) (others have the same setting):

1. Right-click the instance, then **Edit** → **Settings** → **Java**.
2. Tick **Java Installation**, and paste the path as the Java executable.
3. **Test** should find Java 25.0.2. Then launch the game.

Keep a folder that you built or unpacked where it is: the program reads the class library from its `runtime/`. To go back to your Java,
untick the box. Save a copy of worlds that matter to you.

### In the browser

The JVM also runs as WebAssembly: **[play here](https://giammirove.github.io/jvmcraft/play/)**, with Chrome on a computer.
Install Minecraft 26.4.1 with your launcher and start it once, then show the page the launcher's folder. The files and your
worlds stay in the browser, also for the next visit. Multiplayer doesn't work there.

```bash
make web              # the same page on your computer; it needs cmake and ninja, and downloads 2 GB of tools
```

## Benchmarks

```bash
make bench                    # against HotSpot, with a report in benchmarks/report
make bench ARGS=--help
```

## Tests

```bash
make test                     # downloads and compiles them the first time
make test TEST=TestSlotLambda
make check                    # slower checks, as the same output as HotSpot
make pre-push                 # all of these, lint and coverage: the checks that GitHub runs at a push
```

GitHub runs them at every push, and again to see [which lines they reach](https://giammirove.github.io/jvmcraft/coverage/).

Many of them are the work of others. They aren't part of this repository: `make test` downloads them.

| Tests | By | License |
|---|---|---|
| [JSR-166 TCK](https://github.com/openjdk/jdk25u/tree/master/test/jdk/java/util/concurrent/tck) (`java.util.concurrent`) | Doug Lea and the JSR-166 Expert Group | GPL 2, as part of OpenJDK |
| [OpenJDK's tests](https://github.com/openjdk/jdk25u/tree/master/test/jdk) of `java.util.concurrent`, `java.lang.invoke` and records | Oracle and others | GPL 2 |
| [jcstress](https://github.com/openjdk/jcstress), its samples | Oracle, Red Hat and others | GPL 2 |
| [Mauve](https://github.com/ingelabs/mauve), its tests of `java.*` without AWT | the Mauve project | GPL 2 |

`make test` has 111 tests of Mauve. `make mauve` runs all 4,247, on HotSpot too: all but 37 give the same
result ([these](scripts/mauve/differences.txt), half of them of the network). Mauve is older than
JDK 25, so about 3,850 pass on HotSpot, and 3,824 here.

## What is missing

- Virtual threads
- Compilers for ARM: there it only interprets
- The native part of AWT and Swing
- Java agents (`-javaagent`, `-agentlib`)
- The bytecode verifier: run only class files that you trust
- Class unloading
- Garbage collectors other than Serial
- Calls of C functions (`java.lang.foreign`) anywhere but on Linux x64: the client needs them
- Flight Recorder, heap dumps and diagnostic commands (`jcmd`)
- Compiled code for methods with `jsr`, which `javac` no longer produces: they are interpreted

## Options

Those of `java`: `-cp`, `-jar`, `-D`, `-Xint`, `-Xmx4g`, `-Xlog:gc`, `-XX:TieredStopAtLevel=1`, ...
`target/release/jvmcraft -help` lists them. `JAVA_TOOL_OPTIONS` has more, also as for `java`.

## Related work

- [OpenJDK's HotSpot](https://github.com/openjdk/jdk): the model for nearly everything here
- [Ristretto](https://github.com/theseus-rs/ristretto): another JVM in Rust; `bench.py` uses its
  benchmarks and can compare with it
- [Are We Fast Yet](https://github.com/smarr/are-we-fast-yet) (Marr, Daloze and Mössenböck, 2016) and
  [SciMark 2.0](https://math.nist.gov/scimark2/) (Pozo and Miller, NIST): benchmarks, also downloaded
- [The Compressor](https://doi.org/10.1145/1133981.1134023) (Kermany and Petrank, 2006): the full
  garbage collection

## License

[GPL, version 2](LICENSE), as large parts are translated from the C++ and C of
[OpenJDK](https://github.com/openjdk/jdk), which has that license ([NOTICE](NOTICE)):

| Here | From OpenJDK |
|---|---|
| `src/compiler/c1`, `c2` | the compilers C1 (`share/c1`) and C2 (`share/opto`), with the assembler and machine code for x86-64 (`cpu/x86`) |
| `src/compiler/ci`, `code`, `runtime` | what they need around them: profiles, compiled code, calls, deoptimization (`share/ci`, `code`, `runtime`) |
| `src/runtime/copygc`, `oopmap` | the heap and young collection of the Serial collector (`share/gc/serial`), and where frames have references |
| `src/runtime` | locks, safepoints, object headers and layout, JNI, command-line flags |
| `src/native`, `src/class_loader` | method handles, reflection, the native methods of `java.base`, linking of classes |

The interpreter and the full garbage collection work in another way than HotSpot's. The versions of
2025 were under the MIT License.
