#!/bin/bash
# pack.sh VERSION OUT_DIR: the archive of a release, with the program (`make` builds it) and the class library
# (`make jdk`), so that it runs as soon as it is unpacked.
set -euo pipefail
cd "$(dirname "$0")/.."
NAME=jvmcraft-$1-linux-x64
mkdir -p "$2"; OUT=$(cd "$2" && pwd)
DIR=$(mktemp -d "$OUT/pack.XXXX")/$NAME
JDK=$DIR/runtime/openjdk-25

mkdir -p "$JDK/lib"
cp LICENSE NOTICE README.md "$DIR"
strip -o "$DIR/jvmcraft" target/release/jvmcraft
cp -r runtime/java_modules-25 "$DIR/runtime"
cp -r runtime/openjdk-25/{conf,legal,release} "$JDK"
# Without HotSpot, the sources, and what only javac needs.
tar -C runtime/openjdk-25/lib --exclude=./server --exclude=./src.zip --exclude=./ct.sym -cf - . | tar -C "$JDK/lib" -xf -

# lib/modules has the classes once more: only a window as large as that finds them.
tar -C "$(dirname "$DIR")" --owner=0 --group=0 -cf - "$NAME" | xz -T0 --lzma2=preset=6,dict=256MiB > "$OUT/$NAME.tar.xz"
(cd "$OUT" && sha256sum "$NAME.tar.xz" > "$NAME.tar.xz.sha256")
rm -r "$(dirname "$DIR")"
echo "$OUT/$NAME.tar.xz"
