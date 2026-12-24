#!/bin/bash
# Fetch the released Ristretto JVM (github.com/theseus-rs/ristretto), pinned by
# SHA-256, into local/benchmarks/ristretto/ for `bench.py --vs-ristretto` (x86-64 Linux).
# On its first run Ristretto itself downloads a Java 25 class library to ~/.ristretto.
set -euo pipefail
OUT="$(cd "$(dirname "$0")/.." && pwd)/local/benchmarks/ristretto"
VERSION=0.37.0
SHA=edabfc20695ad38ae9f97a1f7cf8791891945474fc4c809515ac7eca6e6b8821
[ "$(uname -sm)" = "Linux x86_64" ] || { echo "no pinned Ristretto release for $(uname -sm)" >&2; exit 1; }
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
curl -fsSL --max-time 180 -o "$TMP/r.tar.gz" \
  "https://github.com/theseus-rs/ristretto/releases/download/v$VERSION/java-x86_64-unknown-linux-gnu.tar.gz"
echo "$SHA  $TMP/r.tar.gz" | sha256sum -c --quiet - || { echo "unexpected contents" >&2; exit 1; }
mkdir -p "$OUT"
tar xzf "$TMP/r.tar.gz" -C "$OUT" java
