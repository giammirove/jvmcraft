#!/bin/bash
# Fetch the standard benchmark suites bench.py runs into local/benchmarks/, unmodified:
#   awfy     Are We Fast Yet, github.com/smarr/are-we-fast-yet (several licenses: awfy/LICENSE.md)
#   scimark2 NIST SciMark 2.0, math.nist.gov/scimark2 (public domain)
# Both are pinned by SHA-256. Then compile them with our drivers
# (benchmarks/java/BenchAwfy.java, BenchSciMark.java) into local/benchmarks/standard,
# for Java 23 so that bench.py can run them on either JDK.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SOURCES="$ROOT/benchmarks/java"
OUT="$ROOT/local/benchmarks"
mkdir -p "$OUT"
JAVAC="${JHOME:-$ROOT/runtime/openjdk-25}/bin/javac"
COMMIT=d3faaf2f9a003c522d900f14acde245afc99c4f7

TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
fetch() { # URL SHA256 FILE
  curl -fsSL --max-time 120 -o "$TMP/$3" "$1"
  echo "$2  $TMP/$3" | sha256sum -c --quiet - || { echo "$1: unexpected contents" >&2; exit 1; }
}

if [ ! -d "$OUT/awfy" ]; then
  fetch "https://github.com/smarr/are-we-fast-yet/archive/$COMMIT.zip" \
    4f394e9d027735d0439b9f26a85f7dad2a22dc8b55a93b5a70162a6f30323add awfy.zip
  unzip -q "$TMP/awfy.zip" -d "$TMP/awfy"
  cp "$TMP/awfy/are-we-fast-yet-$COMMIT/LICENSE.md" "$TMP/awfy/are-we-fast-yet-$COMMIT/benchmarks/Java/src/"
  mv "$TMP/awfy/are-we-fast-yet-$COMMIT/benchmarks/Java/src" "$OUT/awfy"
fi
if [ ! -d "$OUT/scimark2" ]; then
  fetch https://math.nist.gov/scimark2/scimark2src.zip \
    16481e1aa1fc9666ea1a566ada7a5d8f4a51e7939ed1b208b96bd96c1c13fca3 scimark2.zip
  unzip -q "$TMP/scimark2.zip" 'jnt/scimark2/*' README -d "$TMP/scimark2"
  mv "$TMP/scimark2" "$OUT/scimark2"
fi

rm -rf "$OUT/standard"
"$JAVAC" --release 23 -nowarn -d "$OUT/standard" -sourcepath "$OUT/awfy:$SOURCES" "$SOURCES/BenchAwfy.java"
"$JAVAC" --release 23 -nowarn -d "$OUT/standard" -sourcepath "$OUT/scimark2:$SOURCES" "$SOURCES/BenchSciMark.java"
