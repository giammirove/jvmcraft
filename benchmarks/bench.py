#!/usr/bin/env -S python3 -B
"""Benchmarks: JVMCraft against HotSpot, both with the same class library.

  bench.py                       compilers, interpreters and WebAssembly, all default groups
  bench.py --jit --hotspot-jit   only these columns
  bench.py --real --standard     only these groups
  bench.py --rounds 1 --no-peaks a quick look
  bench.py --from --report       the report of the last run again, without running anything

A run of all default groups writes a report to benchmarks/report: a web page, a Markdown page and
charts. The one before it moves to benchmarks/report/history, by its date and commit. Runs of some
groups only do so with --report.

Every run first downloads what is missing and compiles what is out of date.
The rest stays as it is. --setup does that and nothing else.
Each test repeats its work for at least 100 ms and gives the mean time of doing it once. With
compilers a program runs again and again in one process (--seconds). Its time is the mean of the
second half of these runs; the very first one, with the warm-up, is compared separately.
Interpreters need no warm-up: there it runs once.
There are four rounds, each with the tests in another order. Each JVM is the first in two of them.
Peak memory (RSS) is that of a process which runs only this test, for a second, with the heap that
the JVM chooses; --memory compares it in one of 64 MiB.
The numbers of the last run are in local/benchmarks/last.json.
"""
import argparse
from dataclasses import dataclass
import datetime
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import statistics
import subprocess
import sys
import tempfile
import threading

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ROOT / "benchmarks/java"
# What is downloaded or made here, and not committed.
LOCAL = ROOT / "local/benchmarks"
LAST_RUN = LOCAL / "last.json"
OWN_CLASSES = LOCAL / "classes"
STANDARD_CLASSES = LOCAL / "standard"
REPORT = ROOT / "benchmarks/report"
WEB_TOOLS = ROOT / "runtime/web"
WEB_BUILD = ROOT / "target/web_node"
STANDARD = ("BenchAwfy", "BenchSciMark")
RISTRETTO = LOCAL / "ristretto/java"
# As Timing.java prints it: the mean, and the very first run.
TIME = re.compile(r"^\s*(\w+):\s+([\d.]+) ms \(first ([\d.]+) ms", re.M)


@dataclass
class Group:
    key: str
    option: str
    title: str
    note: str
    suites: dict  # class: its tests
    by_default: bool = True
    threads: bool = False


def suite(name, tests):
    return {name: tests.split()}


GROUPS = [
    Group("simple", "simple", "Micro-benchmarks", "Loops, recursion, arrays, sorting, virtual calls, allocation",
          suite("BenchSimple", "sum_10M fib_1M array_10Mx1K sort_5K virtual_5M arraybox_5M str_hash_100K alloc_byte8_10M")),
    Group("hot-paths", "simple", "Fields, casts, strings", "Field access, casts and string concatenation",
          suite("BenchField", "field_20M") | suite("BenchCast", "cast_20M")
          | suite("BenchStrKey", "concat_only put_prebuilt get_prebuilt hashCode_only")),
    Group("real", "real", "Real-world patterns", "Collections, strings and pieces of a game server",
          suite("BenchReal", "hashmap_50K arraylist_1M string_build_50K string_split_50K entity_traverse chunk_fill_500 "
                             "light_propagate collision_500 registry_100K packet_parse_10K")),
    Group("hashmap", "real", "HashMap, step by step", "What a HashMap's time goes to",
          suite("BenchHashProfile", "put_int_50K get_int_50K put_str_50K get_str_50K alloc_50K iface_1M")),
    Group("entity", "entity", "Game-tick patterns", "Overridden methods of 6 classes, enum switch, iterators, forEach",
          suite("BenchEntity", "virtual_mega kind_switch iterator_scan foreach_lambda")),
    Group("calls", "entity", "Calls and switches", "Constructors, lambdas, concatenation, natives, intrinsics, switches",
          suite("BenchCalls", "ctor_6M lambda_5M concat_1M static_native_10M intrinsics_4M switch_30M")),
    Group("ristretto", "ristretto", "Ristretto: interpreter", "Workloads of theseus-rs/ristretto, benchmarks/interpreter",
          suite("BenchRistretto", "int_arithmetic long_arithmetic float_arithmetic double_arithmetic conversions "
                "branch_predictable branch_random tableswitch lookupswitch static_call virtual_call interface_call recursion "
                "array_sequential array_random object_fields allocate_objects allocate_arrays exception_reused exception_fresh "
                "monitor string_scan string_builder arraycopy array_sort hashmap arraylist sieve matrix_multiply")),
    Group("ristretto-gc", "ristretto", "Ristretto: GC", "Operations of its benchmarks/gc, a fixed number of them",
          suite("BenchRistrettoGc", "allocation roots mixed reference_array fragmentation")),
    Group("awfy", "standard", "Are We Fast Yet", "smarr/are-we-fast-yet: 9 micro and 5 macro programs",
          suite("BenchAwfy", "Bounce List Mandelbrot NBody Permute Queens Sieve Storage Towers CD DeltaBlue Havlak Json Richards")),
    Group("scimark", "standard", "SciMark 2.0", "NIST's numerical kernels at their default sizes",
          suite("BenchSciMark", "FFT SOR MonteCarlo SparseMatMult LU")),
    Group("worldgen", "worldgen", "World generation", "Noise, searches and block positions",
          suite("BenchWorldGen", "noise_2M octave_200K binsearch_5M distance_3M blockpos_10M")),
    Group("sum", "sum", "Tight loop", "One loop of a billion rounds", suite("BenchSum", "sum_1B"), by_default=False),
    Group("threads", "threads", "Threads", "The same work split among 1, 2 and 4 threads",
          suite("BenchThreads", "cpu_1t cpu_2t cpu_4t alloc_1t alloc_2t alloc_4t sync_uncont_1t sync_uncont_4t sync_cont_4t"),
          by_default=False, threads=True),
]


@dataclass
class Column:
    key: str
    name: str
    help: str
    options: list

    @property
    def warms_up(self):
        return "-Xint" not in self.options


def all_columns(compiler):
    """In the order of the table. `compiler`: which ones the columns with a JIT use."""
    options = {"c1": ["-XX:TieredStopAtLevel=1"], "c2": ["-XX:-TieredCompilation"]}.get(compiler, [])
    jit = compiler or "JIT"
    return [
        Column("hotspot_jit", f"HotSpot+{jit}", "HotSpot with its compilers", options),
        Column("hotspot_c1", "HotSpot C1", "HotSpot with C1 only", ["-XX:TieredStopAtLevel=1"]),
        Column("hotspot", "HotSpot-Xint", "HotSpot's interpreter", ["-Xint"]),
        Column("jit", f"JVMCraft+{jit}", "JVMCraft with its compilers", options),
        Column("no_jit", "JVMCraft(int)", "JVMCraft's interpreter", ["-Xint"]),
        Column("wasm", "JVMCraft(wasm)", "JVMCraft with its compilers, as WebAssembly in Node", options),
        Column("vs_ristretto", "Ristretto(int)", "the Ristretto JVM's interpreter (x86-64 Linux)", ["-Xint"]),
    ]


# How fast the first is, relative to the second.
COMPARISONS = [("jit", "hotspot_jit"), ("jit", "hotspot_c1"), ("no_jit", "hotspot"), ("wasm", "hotspot_jit"), ("no_jit", "vs_ristretto")]


# --- What the benchmarks need

def run_setup(script, *arguments, **variables):
    print(f"Setting up: {script} {' '.join(arguments)}".rstrip(), flush=True)
    return subprocess.run([ROOT / script, *arguments], env={**os.environ, **variables}).returncode == 0


def is_current(target, *sources):
    return target.exists() and all(s.stat().st_mtime <= target.stat().st_mtime for s in sources)


def jdk_paths(version):
    suffix = "-25" if version == 25 else ""
    jdk, modules = ROOT / f"runtime/openjdk{suffix}", ROOT / f"runtime/java_modules{suffix}"
    # On macOS the JDK is inside a bundle.
    jimage = next((p for p in [jdk / "bin/jimage", *jdk.glob("*.jdk/Contents/Home/bin/jimage")] if p.exists()), None)
    return (jimage.parents[1] if jimage else None), modules


def set_up_jdk(version):
    home, modules = jdk_paths(version)
    if home is None or not (modules / "java.base").is_dir():
        if not run_setup("scripts/setup-jdk.sh", str(version)):
            sys.exit(f"JDK {version} could not be set up")
        home, modules = jdk_paths(version)
    return home, modules


def set_up_classes(groups, home):
    """Compile what is out of date. Without the groups that can't be set up."""
    own = ["Repeat", "Timing", *(name for g in groups for name in g.suites if name not in STANDARD)]
    stale = [SOURCES / f"{name}.java" for name in own
             if not is_current(OWN_CLASSES / f"{name}.class", SOURCES / f"{name}.java")]
    if stale:
        print(f"Compiling {', '.join(s.stem for s in stale)}", flush=True)
        # For Java 23, so that both JDKs can load them.
        subprocess.run([home / "bin/javac", "--release", "23", "-nowarn", "-cp", OWN_CLASSES, "-d", OWN_CLASSES, *stale], check=True)
    if any(name in STANDARD for g in groups for name in g.suites):
        current = all(is_current(STANDARD_CLASSES / f"{n}.class", SOURCES / f"{n}.java", SOURCES / "Timing.java") for n in STANDARD)
        if not current and not run_setup("benchmarks/setup-benchmarks.sh", JHOME=str(home)):
            print("SKIPPED: the standard benchmarks could not be set up")
            return [g for g in groups if g.option != "standard"]
    return groups


def build():
    """The binary, and the features it has. Cargo knows whether there is anything to do."""
    features = os.environ.get("JVMCRAFT_FEATURES", "")
    print(f"Building{f' (more features: {features})' if features else ''}", flush=True)
    command = ["cargo", "build", "--release", "--features", features]
    built = subprocess.run([*command, "--message-format=json"], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    if built.returncode != 0:
        subprocess.run(command, cwd=ROOT)
        sys.exit("The build failed")
    for line in built.stdout.splitlines():
        message = json.loads(line)
        if message.get("executable") and message["target"]["name"] == "jvmcraft":
            return Path(message["executable"]), message["features"]
    sys.exit("cargo built no jvmcraft")


def build_wasm():
    """Whether there is one."""
    if not (WEB_TOOLS / "done").exists() and not run_setup("scripts/setup-web.sh"):
        return False
    print("Building for WebAssembly", flush=True)
    return subprocess.run([ROOT / "web/build.sh", WEB_BUILD, "--node"], stdout=subprocess.DEVNULL).returncode == 0


def node():
    """That of Emscripten: its V8 is the one of Chromium."""
    return max((WEB_TOOLS / "emsdk/node").glob("*/bin/node"))


# --- Running

class Runner:
    def __init__(self, options, home, modules, binary):
        self.options, self.home, self.binary = options, home, binary
        self.environment = {**os.environ, "JMODS": str(modules), "JHOME": str(home)}
        self.failures = []

    def run(self, column, name, tests, seconds):
        """Run these tests of a class, in this order. The milliseconds of each run of each test, and the peak memory of
        the process in MiB, or None if something failed."""
        java = [node(), WEB_BUILD / "jvmcraft.js"] if column.key == "wasm" else [
            {"jit": self.binary, "no_jit": self.binary, "vs_ristretto": RISTRETTO}.get(column.key, self.home / "bin/java")]
        classes = [STANDARD_CLASSES, OWN_CLASSES] if name in STANDARD else [OWN_CLASSES]
        command = [*java, *column.options, "-cp", os.pathsep.join(map(str, classes)), "Repeat", name,
                   *((str(seconds), "4" if seconds > 1 else "1") if column.warms_up else ("0", "1")), *tests]
        pin = (lambda: os.sched_setaffinity(0, self.options.cpus)) if self.options.cpus else None
        with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
            child = subprocess.Popen(command, cwd=ROOT, env=self.environment, stdout=out, stderr=err, preexec_fn=pin)
            late = threading.Event()
            timer = threading.Timer(self.options.timeout, lambda: (late.set(), child.kill()))
            timer.start()
            # Not child.wait(): this one also says what the process used.
            _, status, usage = os.wait4(child.pid, 0)
            timer.cancel()
            child.returncode = os.waitstatus_to_exitcode(status)
            output, detail = ((f.seek(0), f.read().decode(errors="replace"))[1] for f in (out, err))
        times = {}
        for test, ms, first in TIME.findall(output):
            times.setdefault(test, []).append((float(ms), float(first)))
        problem = f"stopped after {self.options.timeout} s" if late.is_set() else f"exit code {child.returncode}" if child.returncode else None
        missing = [t for t in tests if t not in times]
        if problem or missing:
            text = f"{name} on {column.name}: {problem or 'finished'}" + (f", no time for {', '.join(missing)}" if missing else "")
            self.failures.append(text)
            print(f"  FAILED {text}\n{detail[-600:]}".rstrip(), flush=True)
            return times, None
        # In KiB, but in bytes on macOS.
        return times, round(usage.ru_maxrss / (1 << 20 if sys.platform == "darwin" else 1 << 10))

    def run_group(self, group, columns):
        tests = {t: {"name": t, "ms": {}, "first": {}, "mib": {}} for names in group.suites.values() for t in names}
        for name, names in group.suites.items():
            for i in range(self.options.rounds):
                # Another order in each round, as what runs before a test changes how it is compiled. It is the same for
                # all JVMs and in all runs of this script. The JVMs take turns in being the first.
                order = random.Random(f"{name} {i}").sample(names, len(names))
                for column in columns if i % 2 == 0 else columns[::-1]:
                    print(f"  {column.name:<16} {name}, round {i + 1}", flush=True)
                    times, _ = self.run(column, name, order, self.options.seconds)
                    for test, ms in times.items():
                        settled = round(statistics.mean(mean for mean, _ in ms[len(ms) // 2:]), 6)
                        tests[test]["ms"].setdefault(column.key, []).append(settled)
                        if column.warms_up:
                            tests[test]["first"].setdefault(column.key, []).append(ms[0][1])
            if self.options.peaks:
                print(f"  Peak memory      {name}", flush=True)
                # One at a time: HotSpot takes less if the machine is busy.
                for test in names:
                    for column in columns:
                        _, peak = self.run(column, name, [test], 1)
                        if peak is not None:
                            tests[test]["mib"][column.key] = [peak]
        tests = list(tests.values())
        mib = {c.key: [round(mean(t["mib"][c.key][0] for t in tests))] for c in columns if all(c.key in t["mib"] for t in tests)}
        return {"key": group.key, "title": group.title, "note": group.note, "tests": tests, "mib": mib}


def run_memory(options, binary):
    """Peak memory, by benchmarks/gc_rss.py."""
    LAST_RUN.parent.mkdir(parents=True, exist_ok=True)
    file = LAST_RUN.parent / "memory.json"
    command = [sys.executable, "-B", ROOT / "benchmarks/gc_rss.py", "--bin", binary, "--all", "--save", file, "--repeats", str(options.rounds),
               "--workloads", "allocation", "roots", "mixed", "reference-array", "multi-thread", "fragmentation"]
    if subprocess.run(command).returncode != 0:
        return None
    runs = {}
    for run in json.loads(file.read_text()):
        runs.setdefault(run["workload"], {}).setdefault(run["runtime"], []).append(run["rss_mib"])
    return {w: {r: sorted(v)[len(v) // 2] for r, v in by_runtime.items()} for w, by_runtime in runs.items()}


# --- Results

def spread(times):
    """Of the rounds: the fastest, the quartiles with the median between them, and the slowest."""
    quartiles = statistics.quantiles(times, method="inclusive") if len(times) > 1 else times * 3
    return min(times), *quartiles, max(times)


# Milliseconds: what takes less, a compiler has done itself, and left nothing to measure.
LEAST = 0.001


def speed(test, ours, theirs, of="ms"):
    """How many times as fast as theirs: 1.5 is 50 % faster. By the medians; None without both times.
    The same of the "first" runs, and of the "mib" of a test or a group, for less_memory."""
    # Results of earlier versions have no memory.
    a, b = test.get(of, {}).get(ours), test.get(of, {}).get(theirs)
    least = LEAST if of == "ms" else 1
    return max(statistics.median(b), least) / max(statistics.median(a), least) if a and b else None


def less_memory(ratio):
    """In words, what ours needs if theirs needs `ratio` times as much."""
    percent = round((1 / ratio - 1) * 100)
    return f"{-percent} % less" if percent < 0 else f"{percent} % more" if percent else "the same"


def milliseconds(times):
    """The median, and the fastest and the slowest if they differ."""
    low, middle, high = map(short, (min(times), statistics.median(times), max(times)))
    return middle if low == high else f"{middle} ({low}–{high})"


def short(value):
    """One decimal, or two digits if it is small."""
    return f"{value:,.0f}" if value >= 100 or value == int(value) else f"{value:.1f}" if value >= 1 else f"{value:.{1 - math.floor(math.log10(value))}f}" if value >= LEAST else f"<{LEAST}"


def mean(speeds):
    """The geometric mean: a 2 and a 0.5 are a 1."""
    speeds = [s for s in speeds if s is not None]
    return math.exp(sum(map(math.log, speeds)) / len(speeds)) if speeds else None


def range_of_means(tests, ours, theirs):
    """The means of the slowest and the fastest round; None for one round."""
    both = [(t["ms"][ours], t["ms"][theirs]) for t in tests if t["ms"].get(ours) and t["ms"].get(theirs)]
    rounds = min((len(times) for pair in both for times in pair), default=0)
    means = [mean(max(b[i], LEAST) / max(a[i], LEAST) for a, b in both) for i in range(rounds)]
    return (min(means), max(means)) if rounds > 1 else None


def comparisons(results):
    """Those whose columns were both run: the keys, and the names."""
    names = {c["key"]: c["name"] for c in results["columns"]}
    return [(a, b, names[a], names[b]) for a, b in COMPARISONS if a in names and b in names]


BOX = 44


def box_plot(times, low, high):
    """|--[----|--]--| : the fastest, the middle half of the rounds with the median, the slowest."""
    at = [round((t - low) / max(high - low, 1) * (BOX - 1)) for t in spread(times)]
    text = [" "] * BOX
    text[at[0]:at[4] + 1] = "-" * (at[4] + 1 - at[0])
    # The median last: it stays where two are at the same place.
    for i, mark in ((0, "|"), (4, "|"), (1, "["), (3, "]"), (2, "|")):
        text[at[i]] = mark
    return "".join(text)


def print_group(results, group):
    columns, pairs = results["columns"], comparisons(results)
    def shown(r):
        return "--" if r is None else f"{r:.2f}x"
    print(f"\n--- {group['title']} ---")
    if any(len(times) > 1 for t in group["tests"] for times in t["ms"].values()):
        for t in group["tests"]:
            print(t["name"])
            for kind in (("hotspot_jit", "hotspot_c1", "jit", "wasm"), ("hotspot", "no_jit", "vs_ristretto")):
                # Those that are compared with each other have one scale.
                rows = [(c, t["ms"][c["key"]]) for c in columns if c["key"] in kind and c["key"] in t["ms"]]
                for c, times in rows:
                    plot = box_plot(times, min(min(v) for _, v in rows), max(max(v) for _, v in rows))
                    against = "  ".join(f"{shown(speed(t, a, b))} as fast as {theirs}" for a, b, _, theirs in pairs if a == c["key"])
                    print(f"  {c['name']:<16}{milliseconds(times) + ' ms':>26}  {plot}  {against}".rstrip())
        for a, b, ours, theirs in pairs:
            low, high = range_of_means(group["tests"], a, b) or (None, None)
            print(f"geometric mean: {ours} is {shown(mean(speed(t, a, b) for t in group['tests']))} as fast as {theirs}"
                  + (f" (rounds: {shown(low)} to {shown(high)})" if low else ""))
        if group.get("mib"):
            print("peak memory, mean: " + ", ".join(f"{c['name']} {milliseconds(group['mib'][c['key']])} MiB" for c in columns if c["key"] in group["mib"]))
        return
    heads = [f"{ours} vs {theirs}" for _, _, ours, theirs in pairs]
    def line(name, times, speeds):
        print(f"{name:<20}" + "".join(f"{t:>16}" for t in times) + "".join(f"{r:>{len(h) + 3}}" for r, h in zip(speeds, heads)))
    line("Test", [c["name"] for c in columns], heads)
    for t in group["tests"]:
        times = [f"{milliseconds(t['ms'][c['key']])} ms" if c["key"] in t["ms"] else "--" for c in columns]
        line(t["name"], times, [shown(speed(t, a, b)) for a, b, *_ in pairs])
    line("geometric mean", [""] * len(columns), [shown(mean(speed(t, a, b) for t in group["tests"])) for a, b, *_ in pairs])
    if group.get("mib"):
        line("peak memory, mean", [f"{milliseconds(group['mib'][c['key']])} MiB" if c["key"] in group["mib"] else "--" for c in columns], ["--" if (r := speed(group, a, b, "mib")) is None else less_memory(r) for a, b, *_ in pairs])


def first_runs(results, ours, theirs):
    return mean(speed(t, ours, theirs, "first") for g in results["groups"] for t in g["tests"])


def print_overall(results):
    print("\nOverall speed, geometric means (1.5x: the first is 50 % faster)")
    for a, b, ours, theirs in comparisons(results):
        speeds = [s for g in results["groups"] for t in g["tests"] if (s := speed(t, a, b)) is not None]
        if speeds:
            print(f"  {ours + ' vs ' + theirs:<36} {mean(speeds):.2f}x   {len(speeds)} tests")
    for a, b, ours, theirs in comparisons(results):
        if first := first_runs(results, a, b):
            print(f"  {ours + ' vs ' + theirs:<36} {first:.2f}x   the first runs, with the warm-up")
    if any(g.get("mib") for g in results["groups"]):
        print("\nPeak memory, geometric means")
        for a, b, ours, theirs in comparisons(results):
            ratios = [r for g in results["groups"] for t in g["tests"] if (r := speed(t, a, b, "mib")) is not None]
            if ratios:
                print(f"  {ours + ' vs ' + theirs:<36} {less_memory(mean(ratios))}   {len(ratios)} tests")
    for failure in results["failures"]:
        print(f"  FAILED {failure}")


def output_of(*command):
    try:
        return subprocess.run(command, cwd=ROOT, capture_output=True, text=True).stdout.strip()
    except OSError:
        return ""


def fast_cpus():
    """The CPUs that are about as fast as the fastest one: many have slower ones too, and a program that
    gets those takes longer. More than one, for the compilers and collectors run beside the test.
    None if the system can't tell."""
    try:
        speed = {c: int(Path(f"/sys/devices/system/cpu/cpu{c}/cpufreq/cpuinfo_max_freq").read_text()) for c in os.sched_getaffinity(0)}
    except (OSError, AttributeError, ValueError):
        return None
    return {c for c, khz in speed.items() if khz >= 0.9 * max(speed.values())}


def cpu_name():
    try:
        return re.search(r"^model name\s*: (.*)", Path("/proc/cpuinfo").read_text(), re.M).group(1)
    except (OSError, AttributeError):
        return output_of("sysctl", "-n", "machdep.cpu.brand_string") or platform.machine()


def describe(options, columns, home, binary, features):
    """What ran and where, for the head of the results. Reports are made to be published, so
    nothing here names the user or their directories."""
    version = re.search(r"\(build ([^)]*)\)", subprocess.run([home / "bin/java", "-version"], capture_output=True, text=True).stderr)
    changed = " with uncommitted changes" if output_of("git", "status", "--porcelain", "--", "src", "Cargo.toml") else ""
    built = f"commit {output_of('git', 'rev-parse', '--short', 'HEAD')}{changed}" if options.bin is None else f"given: {binary.name}"
    supplies = [p.read_text().strip() for p in Path("/sys/class/power_supply").glob("A*/online")]
    machine = f"{cpu_name()}, {os.cpu_count()} threads, {platform.system()}" + (", on battery" if supplies and "1" not in supplies else "")
    setup = {"Machine": machine, "JDK": f"{version.group(1) if version else options.jdk} (HotSpot, and the class library of both)",
             "JVMCraft": built + (f", features {', '.join(features)}" if features else "")}
    if options.cpus:
        setup["CPUs"] = f"{len(options.cpus)} of them: {','.join(map(str, sorted(options.cpus)))}"
    for prefix, name in (("JVMCRAFT_", "JVMCraft's environment"), ("JAVA_TOOL_OPTIONS", "Java's environment"),
                         ("JDK_JAVA_OPTIONS", "Java's launcher")):
        inherited = [f"{k}={v}" for k, v in sorted(os.environ.items()) if k.startswith(prefix) and k != "JVMCRAFT_FEATURES"]
        if inherited:
            setup[name] = " ".join(inherited)
    for c in columns:
        text = " ".join([{"jit": "jvmcraft", "no_jit": "jvmcraft", "wasm": "node jvmcraft.js", "vs_ristretto": "ristretto"}.get(c.key, "java"), *c.options])
        setup[c.name] = text
    if any(c.key == "wasm" for c in columns):
        setup["Node"] = output_of(node(), "--version")
    if any(c.warms_up for c in columns):
        setup["Times"] = f"each at least 100 ms per test; with compilers the second half of the runs in {options.seconds} s, with interpreters a single run"
    setup["Rounds"] = f"{options.rounds}, and their median; each with the tests in another order, and the JVMs take turns in being the first" if options.rounds > 1 else "1"
    if options.peaks:
        setup["Peak memory"] = "of a process for each test, after a second" + (", with interpreters after a single run" if any(not c.warms_up for c in columns) else "")
    return {k: v.replace(str(ROOT), ".").replace(str(Path.home()), "~") for k, v in setup.items()}


def parse_arguments():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    which = p.add_argument_group("columns (default: the compilers and the interpreters of both, and WebAssembly)")
    names = {"no_jit": "--no-jit", "vs_ristretto": "--vs-ristretto"}
    for c in all_columns(None):
        which.add_argument(names.get(c.key, "--" + c.key.replace("_", "-")), dest=c.key, action="store_true", help=c.help)
    compiler = p.add_argument_group("compare the compilers, with the same ones on both").add_mutually_exclusive_group()
    compiler.add_argument("--c1", dest="compiler", action="store_const", const="c1", help="C1 alone")
    compiler.add_argument("--c2", dest="compiler", action="store_const", const="c2",
                          help="C2 alone; JVMCraft's interpreter collects no profiles, so it knows less here than in --tiered")
    compiler.add_argument("--tiered", dest="compiler", action="store_const", const="tiered", help="C1, then C2 for what is hot")
    groups = p.add_argument_group("groups (default: all but sum, threads and memory)")
    for option in dict.fromkeys(g.option for g in GROUPS):
        groups.add_argument(f"--{option}", action="store_true", help="; ".join(g.title for g in GROUPS if g.option == option))
    groups.add_argument("--memory", action="store_true", help="peak memory in a heap of 64 MiB, against all of HotSpot's collectors (benchmarks/gc_rss.py)")
    groups.add_argument("--all", action="store_true", help="all of them")
    p.add_argument("--rounds", type=int, default=4, help="so many times each: shows the median and the spread; an even number is fair to both")
    p.add_argument("--no-peaks", dest="peaks", action="store_false", help="don't measure the peak memory of each test")
    p.add_argument("--seconds", type=int, default=3, help="with compilers: so long each program runs again and again, at least 4 times")
    p.add_argument("--timeout", type=int, default=300, help="seconds for one class")
    p.add_argument("--cpus", type=lambda s: None if s == "all" else {int(c) for c in s.split(",")}, default=fast_cpus(),
                   help="run on these only, as 0,2, or on all (Linux; default: the fast ones)")
    p.add_argument("--jdk23", dest="jdk", action="store_const", const=23, default=25, help="instead of JDK 25")
    p.add_argument("--bin", type=Path, help="this jvmcraft; don't build one")
    p.add_argument("--setup", action="store_true", help="only download and compile what is missing")
    p.add_argument("--from", dest="source", type=Path, nargs="?", const=LAST_RUN, metavar="FILE",
                   help="show the results in FILE (the last run's), and run nothing")
    report = p.add_mutually_exclusive_group()
    report.add_argument("--report", type=Path, nargs="?", const=REPORT, metavar="DIR",
                        help="write index.html, README.md and the charts (SVG) to DIR (benchmarks/report); the default if all default groups run")
    report.add_argument("--no-report", action="store_true", help="only print the results")
    p.add_argument("--png", action="store_true", help="with a report: the charts as PNG too (needs rsvg-convert)")
    options = p.parse_args()
    if options.rounds < 1:
        p.error("--rounds: at least 1")
    has_all_groups = options.all or not (options.memory or any(getattr(options, g.option) for g in GROUPS))
    if options.report is None and not options.no_report and has_all_groups and not options.source:
        options.report = REPORT
    if options.png and options.report is None:
        p.error("--png goes with a report")
    return options


def run_all(options):
    columns = [c for c in all_columns(options.compiler) if getattr(options, c.key)
               or options.compiler and c.key in ("jit", "hotspot_jit")]
    if not columns:
        columns = [c for c in all_columns(None) if c.key in ("hotspot_jit", "hotspot", "jit", "no_jit", "wasm")]
    chosen = [g for g in GROUPS if options.all or getattr(options, g.option)]
    if not chosen and not options.memory:
        chosen = [g for g in GROUPS if g.by_default]

    home, modules = set_up_jdk(options.jdk)
    chosen = set_up_classes(chosen, home)
    memory = options.memory or options.all
    if memory and not (LOCAL / "ristretto/gc/GcBench.class").exists() and not run_setup("benchmarks/setup-gc-bench.sh"):
        print("SKIPPED: the memory benchmark could not be set up")
        memory = False
    if any(c.key == "vs_ristretto" for c in columns) and not RISTRETTO.exists() and not run_setup("benchmarks/setup-ristretto.sh"):
        print("SKIPPED: Ristretto could not be set up")
        columns = [c for c in columns if c.key != "vs_ristretto"]
    binary, features = (options.bin.resolve(), []) if options.bin else build()
    if any(c.key == "wasm" for c in columns) and not build_wasm():
        print("SKIPPED: the build for WebAssembly failed")
        columns = [c for c in columns if c.key != "wasm"]
    if options.setup:
        print("Everything is there.")
        return None

    setup = describe(options, columns, home, binary, features)
    print(f"\n=== JVMCraft benchmarks (JDK {options.jdk}) ===\n")
    for name, text in setup.items():
        print(f"  {name:<24} {text}")
    now = datetime.datetime.now()
    results = {"date": now.date().isoformat(), "time": now.strftime("%H:%M"), "setup": setup,
               "columns": [{"key": c.key, "name": c.name} for c in columns], "groups": [], "failures": [], "memory": None}
    runner = Runner(options, home, modules, binary)
    for group in chosen:
        print(f"\n{group.title}: {group.note}")
        results["groups"].append(runner.run_group(group, columns))
        print_group(results, results["groups"][-1])
    if memory:
        print("\nPeak memory in a heap of 64 MiB")
        results["memory"] = run_memory(options, binary)
        if results["memory"] is None:
            runner.failures.append("the memory benchmark")
    results["failures"] = runner.failures
    LAST_RUN.parent.mkdir(parents=True, exist_ok=True)
    LAST_RUN.write_text(json.dumps(results, indent=1))
    return results


def main():
    options = parse_arguments()
    if options.source:
        if not options.source.exists():
            sys.exit(f"{options.source}: no such file; run the benchmarks first")
        results = json.loads(options.source.read_text())
        for group in results["groups"]:
            print_group(results, group)
    else:
        results = run_all(options)
        if results is None:
            return 0
    print_overall(results)
    if options.report:
        import bench_report
        print(f"\nReport: {bench_report.write(results, options.report, options.png)}")
    return 1 if results["failures"] else 0


if __name__ == "__main__":
    sys.exit(main())
