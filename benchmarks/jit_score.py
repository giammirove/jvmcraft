#!/usr/bin/env -S python3 -B
"""How many tests of bench.py are as fast with our JIT as with HotSpot's (C1 and C2).

    benchmarks/jit_score.py [--bin PATH] [--rounds N] [--limit 1.1] [--save FILE] [SUITE...]

The suites and tests are those that bench.py runs by default. Each run has two performance
cores of its own (the program's and the compiler's), three runs at a time; the best of N
rounds counts, as a burst of other work only ever makes a run slower. The two JVMs of a
suite run one after the other on the same cores.
"""
import argparse, json, math, os, re, signal, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from queue import Queue

import bench

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CORES = ["0,2", "4,6", "8,10"]


def suites():
    found = {}
    for group in bench.GROUPS:
        if group.by_default:
            for name, tests in group.suites.items():
                found.setdefault(name, []).extend(tests)
    return found


def run(suite, ours, cores, binary):
    classes = bench.STANDARD_CLASSES if suite in bench.STANDARD else bench.OWN_CLASSES
    command = [binary if ours else f"{ROOT}/runtime/openjdk-25/bin/java", "-cp", classes, suite]
    child = subprocess.Popen(["taskset", "-c", cores, *command], cwd=ROOT, text=True, errors="replace",
                             stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    try:
        output, _ = child.communicate(timeout=60)
    except subprocess.TimeoutExpired:
        # The core dump has the stacks of all threads.
        child.send_signal(signal.SIGABRT)
        output, _ = child.communicate()
        print(f"{suite} hangs in {'ours' if ours else 'HotSpot'}: process {child.pid} aborted (coredumpctl info {child.pid}) after\n{output[-300:]}", file=sys.stderr)
    return {name: float(ms) for name, ms, _ in bench.TIME.findall(output)}


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--bin", default=f"{ROOT}/target/release/jvmcraft")
    p.add_argument("--rounds", type=int, default=3)
    p.add_argument("--limit", type=float, default=1.1, help="up to this ratio a test counts as equally fast")
    p.add_argument("--save")
    p.add_argument("suites", nargs="*")
    a = p.parse_args()
    wanted = {s: t for s, t in suites().items() if not a.suites or s in a.suites}
    free = Queue()
    for c in CORES:
        free.put(c)
    best = {}

    def job(suite):
        cores = free.get()
        try:
            return suite, run(suite, False, cores, a.bin), run(suite, True, cores, a.bin)
        finally:
            free.put(cores)

    with ThreadPoolExecutor(len(CORES)) as pool:
        for suite, *results in pool.map(job, list(wanted) * a.rounds):
            for who, times in enumerate(results):
                for test, ms in times.items():
                    pair = best.setdefault((suite, test), [None, None])
                    pair[who] = ms if pair[who] is None else min(pair[who], ms)

    rows = []
    for suite, tests in wanted.items():
        for test in tests:
            hotspot, ours = best.get((suite, test), (None, None))
            ratio = None if ours is None or hotspot is None else max(ours, bench.LEAST) / max(hotspot, bench.LEAST)
            rows.append((suite, test, hotspot, ours, ratio))
    for suite, test, hotspot, ours, ratio in sorted(rows, key=lambda r: -(r[4] or math.inf)):
        shown = "missing" if ratio is None else f"{ratio:6.2f}{'' if ratio <= a.limit else '  slower'}"
        print(f"{suite + '.' + test:36} {hotspot!s:>10} {ours!s:>10} {shown}")
    ratios = [r[4] for r in rows if r[4] is not None]
    good = sum(r <= a.limit for r in ratios)
    print(f"{good} of {len(rows)} ({100 * good / len(rows):.0f} %) at most {a.limit} times HotSpot's time; "
          f"geometric mean {math.exp(sum(map(math.log, ratios)) / len(ratios)):.2f}")
    if a.save:
        json.dump(rows, open(a.save, "w"))


if __name__ == "__main__":
    sys.exit(main())
