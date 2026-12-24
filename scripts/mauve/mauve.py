#!/usr/bin/env -S python3 -B
"""All of Mauve for java.*, but for java.awt, on HotSpot and on JVMCraft: `make mauve`.

Mauve is older than JDK 25, so tests fail on HotSpot too. What counts is whether as many checks pass
and fail in each test. differences.txt has the tests where that isn't so yet; status 1 if there are
others. Every result is in target/mauve/.

  mauve.py [--bin BIN] [--save]    --save: write differences.txt anew
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[2]
HERE = ROOT / "scripts/mauve"
SOURCES = ROOT / "target/jdk-tests/mauve"  # by scripts/setup-jdk-tests.sh
OUT = ROOT / "target/mauve"
CLASSES, NAMES = OUT / "classes", OUT / "tests.txt"
KNOWN = HERE / "differences.txt"
JDK = ROOT / "runtime/openjdk-25"
PROCESSES = 6


def compile_tests():
    if NAMES.exists() and all(f.stat().st_mtime < NAMES.stat().st_mtime for f in HERE.glob("*.java")):
        return
    CLASSES.mkdir(parents=True, exist_ok=True)
    subprocess.run([JDK / "bin/java", HERE / "CompileMauve.java", SOURCES, CLASSES, HERE / "MauveRunner.java", NAMES], check=True)


def run_part(java, names, directory):
    """The result of each test. One that ends or blocks its process doesn't stop the others."""
    # No display: nothing is to appear on it.
    env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
    env |= {"JMODS": str(ROOT / "runtime/java_modules-25"), "JHOME": str(JDK)}
    tests = directory / "tests.txt"
    tests.write_text("\n".join(names))
    results, at = {}, 0
    while at < len(names):
        command = [java, "-Djava.awt.headless=true", "-Xmx512m", "-cp", CLASSES, "gnu.testlet.MauveRunner", tests, str(at)]
        with open(directory / "stderr.txt", "ab") as err:
            child = subprocess.run(command, cwd=directory, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=err, text=True, errors="replace")
        for line in child.stdout.splitlines():
            if line.startswith("START "):
                at = int(line.split()[1])
            elif "RESULT " in line:  # behind what a test printed
                name, result = line[line.index("RESULT ") + 7:].split(" ", 1)
                results[name] = result
        results.setdefault(names[at], f"DIED {child.returncode}")
        at += 1
    return results


def run_all(java, parts):
    """The results of lists of tests, each list in a process and a directory of its own."""
    directory = Path(tempfile.mkdtemp(prefix="mauve"))
    found = {}

    def run(i):
        (directory / str(i) / "tmp").mkdir(parents=True)
        return run_part(java, parts[i], directory / str(i))

    with ThreadPoolExecutor(PROCESSES) as pool:
        for results in pool.map(run, range(len(parts))):
            found |= results
    # Some tests take permissions away.
    for path, _, _ in os.walk(directory, onerror=lambda e: None):
        for entry in [path, *(e.path for e in os.scandir(path) if e.is_dir(follow_symlinks=False))]:
            os.chmod(entry, 0o700)
    shutil.rmtree(directory)
    return found


def counts(result):
    return result.split()[:2]


def passes(result):
    return counts(result) == result.split() and result.endswith(" 0")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bin", type=Path, default=ROOT / "target/release/jvmcraft")
    p.add_argument("--save", action="store_true")
    options = p.parse_args()
    if not SOURCES.is_dir():
        sys.exit("Mauve is missing: scripts/setup-jdk-tests.sh downloads it")
    compile_tests()
    names = NAMES.read_text().split()
    parts = [names[i::PROCESSES] for i in range(PROCESSES)]
    java, jvmcraft = JDK / "bin/java", options.bin.resolve()
    hotspot, ours = run_all(java, parts), run_all(jvmcraft, parts)
    # Tests may disturb others in their process, so those that differ run again, each alone.
    again = [[n] for n in names if counts(hotspot[n]) != counts(ours[n])]
    hotspot |= run_all(java, again)
    ours |= run_all(jvmcraft, again)
    different = [n for n in names if counts(hotspot[n]) != counts(ours[n])]
    for title, results in ("hotspot", hotspot), ("jvmcraft", ours):
        (OUT / f"{title}.txt").write_text("".join(f"{n} {results[n]}\n" for n in names))
    (OUT / "differences.txt").write_text("".join(f"{n}\n  HotSpot  {hotspot[n]}\n  JVMCraft {ours[n]}\n" for n in different))
    if options.save:
        KNOWN.write_text("".join(n + "\n" for n in different))
    known = KNOWN.read_text().split()
    print(f"{len(names)} tests, {len(names) - len(different)} as on HotSpot")
    print(f"All checks pass in {sum(map(passes, ours.values()))}, on HotSpot in {sum(map(passes, hotspot.values()))}")
    for name in known:
        if name not in different:
            print(f"  now as on HotSpot: {name}")
    new = [n for n in different if n not in known]
    for name in new:
        print(f"  DIFFERENT {name}\n    HotSpot  {hotspot[name][:200]}\n    JVMCraft {ours[name][:200]}")
    print(f"Details: {(OUT / 'differences.txt').relative_to(ROOT)}")
    return 1 if new else 0


if __name__ == "__main__":
    sys.exit(main())
