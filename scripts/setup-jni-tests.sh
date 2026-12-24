#!/bin/bash
# setup-jni-tests.sh — build the native libraries of the JNI tests.
set -euo pipefail
cd "$(dirname "$0")/.."
JHOME="${JHOME:-$PWD/runtime/openjdk-25}"

"${CC:-cc}" -O1 -Wall -shared -fPIC -pthread \
    -I"$JHOME/include" -I"$JHOME/include/$(uname -s | tr '[:upper:]' '[:lower:]')" \
    tests/native/jni_functions.c -o tests/native/libjni_functions.so
cargo build --quiet --release --manifest-path tests/native_jni_test/Cargo.toml
