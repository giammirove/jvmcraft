#!/bin/bash
# Fetch the Ristretto JVM's GC benchmark (github.com/theseus-rs/ristretto, benchmarks/gc,
# Apache-2.0 OR MIT), pinned by commit and SHA-256, into local/benchmarks/ristretto/gc/ and compile
# it as they do (--release 8). benchmarks/gc_rss.py runs it.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="$ROOT/local/benchmarks/ristretto/gc"
COMMIT=b68f54e4c9a61dc3a206e654d307594b7fb5f9a7
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
while read -r sha name; do
  curl -fsSL --max-time 60 -o "$TMP/$name" "https://raw.githubusercontent.com/theseus-rs/ristretto/$COMMIT/benchmarks/gc/$name"
  echo "$sha  $TMP/$name" | sha256sum -c --quiet - || { echo "$name: unexpected contents" >&2; exit 1; }
done <<'FILES'
807a2358a746c4f903b1f2319eaede8b725ef04815420fe612b164296e397fe1 GcBench.java
1eee493b0ea56376d9706b6691b2a9d2e9affcfaba98aab5437223254f507898 GcTelemetry.java
FILES
mkdir -p "$OUT"
"$ROOT/runtime/openjdk-25/bin/javac" --release 8 -Xlint:-options -d "$OUT" "$TMP"/*.java
