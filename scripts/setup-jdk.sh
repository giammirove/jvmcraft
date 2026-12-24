#!/bin/bash
# setup-jdk.sh [23|25] — download an OpenJDK release and extract its modules
# into the class tree jvmcraft loads. Detects OS/arch. Default: 25.
#
# NOTE: written to match the documented manual steps (README Quickstart §2-3)
# but only exercised on macOS aarch64 and Linux x86_64 — if it misbehaves on
# your platform, follow the manual steps in the README instead and please
# report it.
#
# Produces:
#   23 (the test suite with JDK=23, bench.py --jdk23):
#     runtime/openjdk/       the JDK itself (JHOME; javac/jimage tooling)
#     runtime/java_modules/  extracted modules (JMODS; java.base/, java.compiler/, ...)
#   25 (default — tests, benchmarks and Minecraft 26.x: its classes are version 69 and it uses java.lang.classfile,
#       which JDK 23's class library rejects above version 67):
#     runtime/openjdk-25/
#     runtime/java_modules-25/
#
# Then set the env vars it prints (or eval its last line).
set -euo pipefail
cd "$(dirname "$0")/.."

FEATURE="${1:-25}"
case "$FEATURE" in
    23)
        VERSION="23.0.2"
        BASE="https://download.java.net/java/GA/jdk23.0.2/6da2a6609d6e406f85c491fcb119101b/7/GPL"
        JDK_DIR="runtime/openjdk"
        MODULES_DIR="runtime/java_modules"
        ;;
    25)
        VERSION="25.0.2"
        BASE="https://download.java.net/java/GA/jdk25.0.2/b1e0dfa218384cb9959bdcb897162d4e/10/GPL"
        JDK_DIR="runtime/openjdk-25"
        MODULES_DIR="runtime/java_modules-25"
        ;;
    *) echo "unsupported JDK feature release '$FEATURE' (expected 23 or 25)"; exit 1 ;;
esac

case "$(uname -s)-$(uname -m)" in
    Darwin-arm64)           PLATFORM="macos-aarch64" ;;
    Darwin-x86_64)          PLATFORM="macos-x64" ;;
    Linux-aarch64)          PLATFORM="linux-aarch64" ;;
    Linux-x86_64)           PLATFORM="linux-x64" ;;
    *) echo "unsupported platform $(uname -s)-$(uname -m)"; exit 1 ;;
esac
TARBALL="openjdk-${VERSION}_${PLATFORM}_bin.tar.gz"
TMP_TAR="/tmp/openjdk-${VERSION}.tar.gz"

mkdir -p runtime
echo "== [1/2] download $TARBALL → $JDK_DIR/"
if [ ! -d "$JDK_DIR" ]; then
    curl -fL --progress-bar "$BASE/$TARBALL" -o "$TMP_TAR"
    # verify against the published checksum
    curl -fsSL "$BASE/$TARBALL.sha256" -o "$TMP_TAR.sha256"
    if command -v shasum >/dev/null; then
        echo "$(cat "$TMP_TAR.sha256")  $TMP_TAR" | shasum -a 256 -c -
    else
        echo "$(cat "$TMP_TAR.sha256")  $TMP_TAR" | sha256sum -c -
    fi
    # Extract into a staging dir and rename at the end, so an interrupted run
    # never leaves a half-populated $JDK_DIR that the check above would skip.
    rm -rf "$JDK_DIR.partial"
    mkdir "$JDK_DIR.partial"
    tar -xzf "$TMP_TAR" -C "$JDK_DIR.partial" --strip-components=1
    mv "$JDK_DIR.partial" "$JDK_DIR"
    rm "$TMP_TAR" "$TMP_TAR.sha256"
fi

# macOS tarballs nest the real home inside a .jdk bundle; Linux is flat.
JHOME_DIR="$(cd "$(dirname "$(find "$JDK_DIR" -name jimage -type f | head -1)")/.." && pwd)"
JIMAGE="$JHOME_DIR/bin/jimage"
MODULES="$JHOME_DIR/lib/modules"

echo "== [2/2] jimage extract → $MODULES_DIR/"
if [ ! -d "$MODULES_DIR/java.base" ]; then
    rm -rf "$MODULES_DIR.partial"
    "$JIMAGE" extract --dir "$MODULES_DIR.partial" "$MODULES"
    mv "$MODULES_DIR.partial" "$MODULES_DIR"
fi
