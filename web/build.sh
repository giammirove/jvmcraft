#!/bin/bash
# build.sh OUT_DIR [--node] [options of emcc]: the JVM as WebAssembly, for a web page, or for Node, with the files of the
# computer. scripts/setup-web.sh is to be run once before.
set -e
cd "$(dirname "$0")/.."; ROOT=$PWD; TOOLS=${WEB_TOOLS:-$ROOT/runtime/web}
OUT=$(mkdir -p "$1"; cd "$1"; pwd); shift
NODE=; if [ "${1:-}" = --node ]; then NODE=1; shift; fi
source "$TOOLS/emsdk/emsdk_env.sh" 2>/dev/null
TARGET=target/web_build; OBJECTS=$ROOT/$TARGET/native; mkdir -p "$OBJECTS"

# Our native side, and the table of its functions.
FLAGS="-O2 -pthread -fwasm-exceptions -Wno-unused-value"
INCLUDES="-I$TOOLS/src/stb -I$TOOLS/src/stb/deprecated -I$TOOLS/src/shaderc/libshaderc/include -I$TOOLS/src/shaderc/third_party/spirv-tools/include -I$TOOLS/src/SPIRV-Cross -I$EMSDK/upstream/emscripten/system/lib/wasmfs"
jobs=()
# Objects whose source is gone would be linked as well.
for object in "$OBJECTS"/*.c.o "$OBJECTS"/*.cpp.o; do
    [ ! -e "$object" ] || [ -e "web/native/$(basename "$object" .o)" ] || rm "$object"
done
for file in web/native/*.c web/native/*.cpp; do
    object=$OBJECTS/$(basename "$file").o
    if [ "$file" -nt "$object" ] || [ web/native/web.h -nt "$object" ] || [ web/native/gl.h -nt "$object" ]; then
        case $file in *.cpp) compiler="em++ -std=c++20";; *) compiler="emcc -std=gnu23";; esac
        $compiler $FLAGS $INCLUDES -sUSE_FREETYPE=1 -c "$file" -o "$object" & jobs+=($!)
    fi
done
for job in "${jobs[@]}"; do wait "$job"; done
{
    echo '#include <stddef.h>'
    names=$("$EMSDK/upstream/bin/llvm-nm" --defined-only --extern-only "$OBJECTS"/*.c.o "$OBJECTS"/*.cpp.o | awk '$2 == "T" && $3 ~ /^(java_|Java_)/ { print $3 }' | sort -u)
    for name in $names; do echo "void $name(void);"; done
    echo 'typedef struct { const char* name; void* function; } Function;'
    echo 'const Function web_functions[] = {'
    # In the order of strcmp, for bsearch.
    for name in $names; do echo "${name#java_} $name"; done | LC_ALL=C sort | while read -r name function; do echo "    { \"$name\", (void*)$function },"; done
    echo '};'
    echo 'const int web_function_count = sizeof web_functions / sizeof *web_functions;'
} > "$OBJECTS/functions_table.c"
emcc $FLAGS -c "$OBJECTS/functions_table.c" -o "$OBJECTS/functions_table.o"

LIBRARIES=$(find "$TOOLS/build/shaderc/libshaderc/libshaderc.a" "$TOOLS"/build/shaderc/libshaderc_util/*.a "$TOOLS"/build/shaderc/third_party/glslang -name '*.a')
LIBRARIES="$LIBRARIES $TOOLS/build/shaderc/third_party/spirv-tools/source/opt/libSPIRV-Tools-opt.a $TOOLS/build/shaderc/third_party/spirv-tools/source/libSPIRV-Tools.a"
LIBRARIES="$LIBRARIES $TOOLS/build/spvc/libspirv-cross-c.a $TOOLS/build/spvc/libspirv-cross-reflect.a $TOOLS/build/spvc/libspirv-cross-glsl.a $TOOLS/build/spvc/libspirv-cross-core.a"
LINK=(-pthread -fwasm-exceptions -lc++ -lc++abi -lopenal "--js-library=$ROOT/web/library.js" $LIBRARIES -sUSE_FREETYPE=1
    -sPROXY_TO_PTHREAD -sEXIT_RUNTIME -sWASM_BIGINT -sALLOW_TABLE_GROWTH -sSTACK_SIZE=1MB -sPTHREAD_POOL_SIZE_STRICT=0
    -sMIN_WEBGL_VERSION=2 -sMAX_WEBGL_VERSION=2)
if [ -n "$NODE" ]; then
    START=("$ROOT/web/node/start.c")
    for object in "$OBJECTS"/*.o; do [ "$(basename "$object")" = start.cpp.o ] || START+=("$object"); done
    LINK+=("${START[@]}" "--pre-js=$ROOT/web/node/environment.js" -sNODERAWFS -sPTHREAD_POOL_SIZE=16
        -sALLOW_MEMORY_GROWTH -sINITIAL_MEMORY=512MB -sMAXIMUM_MEMORY=4GB -Wno-pthreads-mem-growth)
else
    LINK+=("$OBJECTS"/*.o -sWASMFS -sJSPI -sENVIRONMENT=web,worker -sPTHREAD_POOL_SIZE=24 -sOFFSCREENCANVAS_SUPPORT=0
        -sINITIAL_MEMORY=4294901760 -sMAXIMUM_MEMORY=4294901760 -sEXPORTED_RUNTIME_METHODS=HEAP32)
fi
LINK+=("$@")
export RUSTFLAGS="-C target-feature=+tail-call,+atomics,+bulk-memory -Zemscripten-wasm-eh"
# The hash makes Cargo link again when they change.
OPTIONS=(-C "metadata=$(cat "$OBJECTS"/*.o web/library.js web/node/* | sha1sum | cut -c1-16)")
for option in "${LINK[@]}"; do OPTIONS+=(-C "link-arg=$option"); done
export CFLAGS_wasm32_unknown_emscripten="-pthread -fwasm-exceptions" CARGO_PROFILE_RELEASE_LTO=${LTO:-off} CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_PROFILE_RELEASE_DEBUG=0
cargo rustc --release --target wasm32-unknown-emscripten -Zbuild-std=std,panic_unwind --target-dir $TARGET -- "${OPTIONS[@]}" </dev/null
cp $TARGET/wasm32-unknown-emscripten/release/jvmcraft.{js,wasm} "$OUT/"
[ -z "$NODE" ] || exit 0

# The rest of the page.
cp web/{index.html,page.js,game.js,service.js} "$OUT/"
python3 -B web/library.py "$OUT"
for file in LICENSE NOTICE runtime/openjdk-25/legal/java.base/* "$EMSDK/upstream/emscripten/LICENSE" "$EMSDK"/upstream/emscripten/cache/ports/freetype/*/LICENSE.TXT \
    "$TOOLS"/src/{shaderc,SPIRV-Cross,stb,shaderc/third_party/spirv-tools}/LICENSE "$TOOLS/src/shaderc/third_party/glslang/LICENSE.txt"; do
    printf '\n==== %s\n\n' "${file#"$TOOLS/src/"}"; cat "$file"
done | sed "s|$ROOT/||" > "$OUT/licenses.txt"
