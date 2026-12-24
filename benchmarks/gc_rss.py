#!/usr/bin/env -S python3 -B
"""Peak memory of the whole process (RSS), JVMCraft against HotSpot 25's collectors.

As the Ristretto JVM measures it (github.com/theseus-rs/ristretto, benchmarks/gc/PERFORMANCE.md):
their GcBench in a heap of 64 MiB (-Xms and -Xmx) on two CPUs, 3 s to warm up and 5 s measured as
fast as it goes, and the median of three processes. With --int 2 s, 3 s and the interpreters.

  benchmarks/gc_rss.py [--bin target/release/jvmcraft] [--all] [--int] [--workloads roots mixed]
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import queue
import signal
import statistics
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
CLASSES = ROOT / "local/benchmarks/ristretto/gc"
WORKLOADS = ["control", "allocation", "roots", "mixed", "reference-array"]
STRESS = ["multi-thread", "fragmentation"]
OURS = "JVMCraft"
COLLECTORS = {
    "Serial": ["-XX:+UseSerialGC"],
    "Parallel": ["-XX:+UseParallelGC"],
    "G1": ["-XX:+UseG1GC"],
    "ZGC": ["-XX:+UseZGC"],
    "Shenandoah": ["-XX:+UseShenandoahGC"],
    "Shen. gen": ["-XX:+UseShenandoahGC", "-XX:ShenandoahGCMode=generational"],
}
SEED = 42


def expected_checksum(workload, count):
    """The sum of what `count` operations return, each by the low 7 bits of its number."""
    def result(mark):
        return mark if workload == "control" else 16 * mark + 120 if workload == "roots" else 2 * mark
    rounds, rest = divmod(count, 128)
    return rounds * sum(map(result, range(128))) + sum(map(result, range(rest)))


def run(runtime, workload, options, cpus):
    arguments = [workload, str(options.seconds * 1000), str(options.warmup * 1000), "0", str(SEED)]
    environment = {k: v for k, v in os.environ.items() if not k.startswith("JVMCRAFT_")}
    with tempfile.TemporaryDirectory() as directory:
        log, out, err = (Path(directory) / name for name in ("gc.log", "out", "err"))
        if runtime == OURS:
            command = [str(options.bin), f"-Xms{options.heap}m", f"-Xmx{options.heap}m", *(["-Xint"] if options.int else []),
                       "-cp", str(CLASSES), "GcBench", *arguments]
        else:
            command = [str(ROOT / "runtime/openjdk-25/bin/java"), *COLLECTORS[runtime], f"-Xms{options.heap}m",
                       f"-Xmx{options.heap}m", f"-XX:ActiveProcessorCount={len(cpus)}",
                       f"-Xlog:gc*,safepoint:file={log}:uptime,level,tags", *(["-Xint"] if options.int else []),
                       "-cp", str(CLASSES), "GcBench", *arguments]
        with out.open("w") as stdout, err.open("w") as stderr:
            child = subprocess.Popen(command, env=environment, stdout=stdout, stderr=stderr,
                                     start_new_session=True, preexec_fn=lambda: os.sched_setaffinity(0, cpus))
            timer = threading.Timer(options.timeout, os.killpg, (child.pid, signal.SIGKILL))
            timer.start()
            _, status, usage = os.wait4(child.pid, 0)
            timer.cancel()
            child.returncode = os.waitstatus_to_exitcode(status)
        line = next((l for l in out.read_text().splitlines() if l.startswith("GC_RESULT ")), None)
        if child.returncode != 0 or line is None:
            sys.exit(f"{runtime} {workload}: exit code {child.returncode}\n{(out.read_text() + err.read_text())[-2000:]}")
        result = json.loads(line.removeprefix("GC_RESULT "))
        if result["checksum"] != expected_checksum(workload, result["completed"]):
            sys.exit(f"{runtime} {workload}: wrong checksum")
        return {
            "rss_mib": usage.ru_maxrss / 1024,
            "ops_per_s": result["completed"] / (result["elapsed_ns"] / 1e9),
            "stall_ms": result["service"]["max_ns"] / 1e6,
        }


def is_supported(collector):
    """Oracle's builds have no Shenandoah."""
    command = [ROOT / "runtime/openjdk-25/bin/java", *COLLECTORS[collector], "-version"]
    return subprocess.run(command, capture_output=True).returncode == 0


def table(title, runtimes, workloads, results, key, show):
    print(f"\n{title}")
    print(f"{'':<17}" + "".join(f"{r:>12}" for r in runtimes))
    for w in workloads:
        print(f"{w:<17}" + "".join(f"{show(results[r, w][key]):>12}" for r in runtimes))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", type=Path, default=ROOT / "target/release/jvmcraft")
    parser.add_argument("--all", action="store_true", help="all collectors that the JDK has, not only Serial and G1")
    parser.add_argument("--runtimes", nargs="+", choices=[OURS, *COLLECTORS], help="only these")
    parser.add_argument("--int", action="store_true", help="interpreters only")
    parser.add_argument("--workloads", nargs="+", choices=WORKLOADS + STRESS, default=WORKLOADS)
    parser.add_argument("--heap", type=int, default=64, help="MiB")
    parser.add_argument("--warmup", type=int, help="seconds")
    parser.add_argument("--seconds", type=int)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--cpus", nargs="+", default=["0,2"],
                        help="CPUs of a process; several sets run as many at a time, for RSS only: "
                             "they slow each other down")
    parser.add_argument("--save", type=Path, help="all numbers, as JSON")
    options = parser.parse_args()
    options.warmup = options.warmup or (2 if options.int else 3)
    options.seconds = options.seconds or (3 if options.int else 5)
    options.bin = options.bin.resolve()
    if not (CLASSES / "GcBench.class").exists():
        subprocess.run([ROOT / "benchmarks/setup-gc-bench.sh"], check=True)

    runtimes = options.runtimes or [OURS, *(COLLECTORS if options.all else ["Serial", "G1"])]
    missing = [r for r in runtimes if r != OURS and not is_supported(r)]
    if missing:
        print(f"not in this JDK: {', '.join(missing)}", flush=True)
        runtimes = [r for r in runtimes if r not in missing]
    places = queue.Queue()
    for cpus in options.cpus:
        places.put({int(c) for c in cpus.split(",")})

    def job(which):
        cpus = places.get()
        try:
            return run(*which, options, cpus)
        finally:
            places.put(cpus)

    jobs = [(r, w) for _ in range(options.repeats) for w in options.workloads for r in runtimes]
    with ThreadPoolExecutor(len(options.cpus)) as pool:
        runs = list(pool.map(job, jobs))
    results = {}
    for which in dict.fromkeys(jobs):
        mine = [r for j, r in zip(jobs, runs) if j == which]
        results[which] = {k: statistics.median(r[k] for r in mine) for k in mine[0]}
    if options.save:
        options.save.write_text(json.dumps([{"runtime": r, "workload": w, **run} for (r, w), run in zip(jobs, runs)], indent=1))

    print(f"heap {options.heap} MiB, {options.warmup} s + {options.seconds} s, median of {options.repeats}, "
          f"{'interpreters' if options.int else 'compilers'}, CPUs {' '.join(options.cpus)}")
    shown = (runtimes, options.workloads, results)
    table("Peak RSS, MiB", *shown, "rss_mib", lambda v: f"{v:.1f}")
    table("Million operations per second", *shown, "ops_per_s", lambda v: f"{v / 1e6:.2f}")
    table("Longest operation, ms", *shown, "stall_ms", lambda v: f"{v:.2f}")


if __name__ == "__main__":
    main()
