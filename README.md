# JVMCraft

[![CI](https://github.com/giammirove/jvmcraft/actions/workflows/ci.yml/badge.svg)](https://github.com/giammirove/jvmcraft/actions/workflows/ci.yml)

A JVM in Rust whose only aim is to run **Minecraft**. Server and client of 26.4.1 work: you can
create a world, join, dig and build. Other programs may run too, but what Minecraft doesn't need may be missing.

It has a threaded interpreter, ports of HotSpot's C1 and C2 compilers and a generational garbage
collector, about 57,000 lines of Rust. The class library is that of OpenJDK 25.

**1.2x the speed of HotSpot, with 29 % less peak memory** (geometric means of 98 tests, Linux x64,
both with their compilers; [all results](https://giammirove.github.io/jvmcraft/), also
[as Markdown](benchmarks/report/README.md)):

<picture><source media="(prefers-color-scheme: dark)" srcset="benchmarks/report/images/overview-dark.svg"><img alt="Speed by group of benchmarks" src="benchmarks/report/images/overview.svg"></picture>

> **Note:** This is a personal side project — my first big Rust project.

## Quickstart

You need [Rust](https://rustup.rs/), `curl` and `unzip`.

```bash
make
javac -d target/hello tests/classes/programs/print/Print.java
make run ARGS="-cp target/hello print.Print"
```

The first `make run` also downloads OpenJDK 25, into `runtime/`.

## Minecraft

```bash
make minecraft        # the first time, also downloads the server and accepts its EULA
```

That is the server. For the client, choose `target/release/jvmcraft` as the Java executable in MultiMC or
Prism Launcher.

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
```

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
- UDP and IPv6 sockets
- The native part of AWT and Swing
- Calls of C functions (`java.lang.foreign`) anywhere but on Linux x64: the client needs them
- Flight Recorder, and part of `java.lang.management`
- Access checks between modules in bytecode (reflection has them)
- `jsr`, `ret`, `goto_w` and `jsr_w`, which `javac` no longer produces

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
