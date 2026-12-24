#!/bin/bash
# Unpack the Minecraft 1.21.4 server, which some tests of src/vm_tests/minecraft.rs name the
# obfuscated classes of, into one directory with its libraries, and compile our tests that use
# the libraries (jopt-simple, JNA). It is Mojang's (https://aka.ms/MinecraftEULA) and never
# committed. The server that run_minecraft.sh runs is a different one, and isn't touched.
#
# usage: scripts/setup-minecraft-tests.sh [OUTPUT_DIR=local/minecraft/server_classes]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/local/minecraft/server_classes}"
CACHE="$ROOT/target/jdk-tests"
URL=https://piston-data.mojang.com/v1/objects/4707d00eb834b446575d89a61a11b5d548d8c001/server.jar
SHA256=1066970b09e9c671844572291c4a871cc1ac2b85838bf7004fa0e778e10f1358
JAR=$CACHE/server-1.21.4.jar
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT
mkdir -p "$CACHE" "$OUT"

[ -f "$JAR" ] || curl -fsSL --max-time 300 -o "$JAR" "$URL"
echo "$SHA256  $JAR" | sha256sum -c --quiet - || { echo "$URL: unexpected contents" >&2; exit 1; }
unzip -q "$JAR" 'META-INF/versions/*' 'META-INF/libraries/*' -d "$TMP"
# The server's own classes last: they come first on the bundler's class path.
find "$TMP/META-INF/libraries" -name '*.jar' -exec unzip -qo {} -d "$OUT" \;
unzip -qo "$TMP/META-INF/versions/1.21.4/server-1.21.4.jar" -d "$OUT"
# Not into $OUT, where javac looks for classes too: the server has a class `com`, which would hide the package.
"$ROOT/runtime/openjdk-25/bin/javac" --release 23 -nowarn -d "$TMP/tests" \
  -cp "$(find "$TMP/META-INF/libraries" -name 'jna-5*.jar' -o -name 'jopt-simple-*.jar' | tr '\n' ':')" \
  "$ROOT/tests/classes/TestJnaLoadFails.java" "$ROOT/tests/classes/TestOptionParser2.java"
"$ROOT/runtime/openjdk-25/bin/javac" --release 23 -nowarn -d "$TMP/tests" -cp "$OUT" "$ROOT/tests/classes/TestMcArrayVoxelShape.java"
cp "$TMP"/tests/*.class "$OUT/"
# The programs that setup-tests.sh couldn't compile without the libraries.
P="$ROOT/tests/classes/programs"
for f in "$P"/*.java; do
  [ -f "${f%.java}.class" ] || "$ROOT/runtime/openjdk-25/bin/javac" --release 23 -nowarn -d "$P" -cp "$P:$OUT" "$f"
done
echo "$(find "$OUT" -name '*.class' | wc -l) classes in $OUT"
