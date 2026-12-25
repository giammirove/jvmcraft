#!/bin/bash
# setup-web.sh: what web/build.sh needs, in runtime/web (or DIR): Emscripten, and the libraries that LWJGL brings as
# native code: shaderc, SPIRV-Cross and stb. About 2 GB. What is there already stays.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p "${1:-runtime/web}/src" && cd "${1:-runtime/web}"
EMSCRIPTEN=4.0.12

fetch() { # DIR URL COMMIT
    [ -f "$1/.git/fetched" ] && return
    git init -q "$1"
    git -C "$1" fetch -q --depth 1 "$2" "$3"
    git -C "$1" checkout -q FETCH_HEAD
    touch "$1/.git/fetched"
}

fetch emsdk https://github.com/emscripten-core/emsdk 8a318c8b9a41a21936328f0fdff3498d46b7b518
emsdk/emsdk install $EMSCRIPTEN
emsdk/emsdk activate $EMSCRIPTEN >/dev/null
source emsdk/emsdk_env.sh 2>/dev/null
(cd "$OLDPWD" && rustup component add rust-src)

fetch src/stb https://github.com/nothings/stb 21866938dc8288aec83f31bb02e655a0d3847cd7
fetch src/SPIRV-Cross https://github.com/KhronosGroup/SPIRV-Cross 41c2648c7d1d45b9c97922af2f6ad75e26802c29
fetch src/shaderc https://github.com/google/shaderc 3a6c74a0bd91523d55f9b7a134a5e87a353743c1
fetch src/shaderc/third_party/glslang https://github.com/KhronosGroup/glslang 09a3ada069909a4d14d9a52567fff79a36237400
fetch src/shaderc/third_party/spirv-headers https://github.com/KhronosGroup/SPIRV-Headers ce4f29cd5a7b810166292fcf2bb0f7fb9918c60e
fetch src/shaderc/third_party/spirv-tools https://github.com/KhronosGroup/SPIRV-Tools 893d515ff6a15780e0e08702984e839fe3833ddc
# clang crashes when it optimizes this file.
grep -q O0 src/SPIRV-Cross/CMakeLists.txt ||
    echo 'set_source_files_properties(spirv_glsl.cpp PROPERTIES COMPILE_OPTIONS -O0)' >> src/SPIRV-Cross/CMakeLists.txt

FLAGS="-pthread -fwasm-exceptions"
emcmake cmake -G Ninja -S src/shaderc -B build/shaderc -DCMAKE_BUILD_TYPE=Release \
    -DCMAKE_C_FLAGS="$FLAGS -sSUPPORT_LONGJMP=wasm -O2" -DCMAKE_CXX_FLAGS="$FLAGS -sSUPPORT_LONGJMP=wasm -O2" \
    -DSHADERC_SKIP_{TESTS,EXAMPLES,COPYRIGHT_CHECK}=ON -DSPIRV_SKIP_{EXECUTABLES,TESTS}=ON -DENABLE_GLSLANG_BINARIES=OFF -DEFFCEE_BUILD_TESTING=OFF
ninja -C build/shaderc libshaderc/libshaderc.a
emcmake cmake -G Ninja -S src/SPIRV-Cross -B build/spvc -DCMAKE_BUILD_TYPE=Release "-DCMAKE_CXX_FLAGS_RELEASE=-O2 -DNDEBUG" -DCMAKE_CXX_FLAGS="$FLAGS" \
    -DSPIRV_CROSS_{CLI,ENABLE_TESTS,ENABLE_HLSL,ENABLE_MSL,ENABLE_CPP}=OFF -DSPIRV_CROSS_ENABLE_C_API=ON
ninja -C build/spvc
touch done
