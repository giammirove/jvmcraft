#!/bin/bash
# The compilers' unit tests: compiler_tests.sh [FILTER] [ARGS OF THE TEST BINARY...]
cd "$(dirname "$0")/.." || exit
export JMODS=$PWD/runtime/java_modules-25 JHOME=$PWD/runtime/openjdk-25
F=${1:-compiler::}; shift
# Without link-time optimization, and with debug assertions: built sooner, and stricter.
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=64 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=true \
  exec cargo test --release --offline --target-dir "${TARGET:-/tmp/tgt_c1dbg}" "$F" -- "$@"
