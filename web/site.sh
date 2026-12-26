#!/bin/bash
# site.sh OUT_DIR: the website without the game: home.html, with the numbers of the last benchmark report, that report,
# and the installer.
set -euo pipefail
cd "$(dirname "$0")/.."
REPORT=benchmarks/report/README.md
number() { sed -n "s/^- \*\*\(.*\)\*\* JVMCraft+JIT: $1 HotSpot+JIT:.*/\1/p" $REPORT; }
SPEED=$(number "speed relative to") MEMORY=$(number "peak memory compared with")
[ -n "$SPEED" ] && [ -n "$MEMORY" ] || { echo "no numbers in $REPORT"; exit 1; }
mkdir -p "$1"
cp -r benchmarks/report "$1/benchmarks"
cp scripts/install.sh "$1"
sed "s/@SPEED@/$SPEED/; s/@MEMORY@/$MEMORY/" web/home.html > "$1/index.html"
