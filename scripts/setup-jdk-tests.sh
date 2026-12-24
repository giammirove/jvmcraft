#!/bin/bash
# Compile the third-party tests that the test suite runs (tests/conformance.rs and others),
# unmodified, with our drivers for them:
#   jdk    JSR-166 TCK, java.util.concurrent, java.lang.invoke, ObjectMethods and records:
#          github.com/openjdk/jdk25u, the release that runtime/openjdk-25 is (GPL 2)
#   mauve  the testlets of scripts/mauve/MauveRunner.java: github.com/ingelabs/mauve (GPL 2)
#   JUnit 4, Hamcrest and TestNG from Maven Central
# They are the tests of JDK 25 and use what is new in it, so they need the suite's default JDK.
# git checks the commits, and SHA-256 the jars. The downloads stay in target/jdk-tests.
#
# scripts/setup-tests.sh runs this, too.
# usage: scripts/setup-jdk-tests.sh [OUTPUT_DIR=tests/classes]
# JDK_SRC=DIR: take the JDK's tests from this checkout instead.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/tests/classes}"
JDK="$ROOT/runtime/openjdk-25"
CACHE="$ROOT/target/jdk-tests"
JDK_TAG=jdk-25.0.2-ga JDK_COMMIT=405a5699ebd097464ed3fc9345414b0774a2edc9
MAUVE_COMMIT=f21a57f11bc12213386bd0abae7513dd6e531b52
MAVEN=https://repo1.maven.org/maven2
mkdir -p "$CACHE" "$OUT"
TMP="$(mktemp -d)"; trap 'rm -rf "$TMP"' EXIT

fetch() { # URL SHA256 FILE
  [ -f "$CACHE/$3" ] || curl -fsSL --max-time 120 -o "$CACHE/$3" "$1"
  echo "$2  $CACHE/$3" | sha256sum -c --quiet - || { echo "$1: unexpected contents" >&2; exit 1; }
}
clone() { # URL COMMIT DIR PATH...
  local url=$1 commit=$2 dir=$CACHE/$3; shift 3
  if [ "$(git -C "$dir" rev-parse HEAD 2>/dev/null)" != "$commit" ]; then
    git init -q "$dir"
    git -C "$dir" sparse-checkout set "$@"
    git -C "$dir" fetch -q --depth 1 --filter=blob:none "$url" "$commit"
    git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
  fi
}

fetch $MAVEN/junit/junit/4.13.2/junit-4.13.2.jar \
  8e495b634469d64fb8acfa3495a065cbacc8a0fff55ce1e31007be4c16dc57d3 junit-4.13.2.jar
fetch $MAVEN/org/hamcrest/hamcrest-core/1.3/hamcrest-core-1.3.jar \
  66fdef91e9739348df7a096aa384a5685f4e875584cce89386a7a47251c4d8e9 hamcrest-core-1.3.jar
fetch $MAVEN/org/testng/testng/7.9.0/testng-7.9.0.jar \
  cb91f2721c94c818a3ee6497e2a4cfb4ed62b905d88e04a5c615325acfd65af9 testng-7.9.0.jar
fetch $MAVEN/com/beust/jcommander/1.82/jcommander-1.82.jar \
  deeac157c8de6822878d85d0c7bc8467a19cc8484d37788f7804f039dde280b1 jcommander-1.82.jar
fetch $MAVEN/org/slf4j/slf4j-api/2.0.9/slf4j-api-2.0.9.jar \
  0818930dc8d7debb403204611691da58e49d42c50b6ffcfdce02dadb7c3c2b6c slf4j-api-2.0.9.jar
clone https://github.com/ingelabs/mauve $MAUVE_COMMIT mauve gnu/testlet
if [ -z "${JDK_SRC:-}" ]; then
  JDK_SRC=$CACHE/jdk
  clone https://github.com/openjdk/jdk25u $JDK_COMMIT jdk test/jdk/java/util/concurrent \
    test/jdk/java/lang/invoke test/jdk/java/lang/runtime test/hotspot/jtreg/runtime/records
fi

LIBS="$CACHE/junit-4.13.2.jar:$CACHE/hamcrest-core-1.3.jar:$CACHE/testng-7.9.0.jar:$CACHE/jcommander-1.82.jar:$CACHE/slf4j-api-2.0.9.jar"
compile() { # FILE...
  "$JDK/bin/javac" -nowarn -Xlint:none -proc:none -encoding UTF-8 -d "$TMP/classes" \
    --add-exports java.base/jdk.internal.util=ALL-UNNAMED -cp "$TMP/classes" "$@" 2>&1 | { grep -v '^Note: ' || true; }
}
mkdir "$TMP/classes"
# The tests load one directory, so what they need of the libraries is in it too.
for jar in ${LIBS//:/ }; do unzip -qo "$jar" '*.class' -d "$TMP/classes"; done
rm -rf "$TMP/classes/META-INF" "$TMP/classes/module-info.class"

T=$JDK_SRC/test/jdk/java
echo "JSR-166 TCK..."
compile "$T"/util/concurrent/tck/*.java "$ROOT/scripts/tck/TckRunner.java"

echo "java.util.concurrent..."
J=()
# Those that tests/conformance.rs names. Where the JDK has several of a name: the one that is here.
declare -A ONE_OF=([Basic]=CyclicBarrier [GCRetention]=ScheduledThreadPoolExecutor [Stress]=DelayQueue [ToArray]=LinkedBlockingQueue)
for name in $({ sed -n '/^programs! { juc/,/^}/p' "$ROOT/tests/conformance.rs" | sed -n '/^    [#A-Z]/{ s/#\[[^]]*\]//g; p }'
               echo RemovePollRace NQueensCS ThrowingRunnable ThreadLessCommon; } | tr -s ' ' '\n' | sort -u); do
  if [ -n "${ONE_OF[$name]:-}" ]; then f=$T/util/concurrent/${ONE_OF[$name]}/$name.java
  else f=$(find "$T/util/concurrent" -name "$name.java"); fi
  [ -f "$f" ] || { echo "$name.java: not one file: '$f'" >&2; exit 1; }
  J+=("$f")
done
compile "$ROOT/scripts/tck/testlib/jdk/test/lib/Utils.java"
compile "${J[@]}"

echo "java.lang.invoke, java.lang.runtime, records..."
compile "$T"/lang/invoke/{FoldTest,LoopCombinatorTest,FilterArgumentsTest,CountedLoopIterationCountsTest}.java \
  "$T/lang/runtime/ObjectMethodsTest.java" "$JDK_SRC/test/hotspot/jtreg/runtime/records/recordReflectionTest.java"

echo "Mauve..."
M=()
for class in $(sed -n '/CURATED = """/,/""";/{/"""/!p}' "$ROOT/scripts/mauve/MauveRunner.java"); do
  M+=("$CACHE/mauve/gnu/testlet/java/lang/${class//.//}.java")
done
mkdir -p "$TMP/mauve/gnu/testlet"
sed 's/@[A-Za-z_]*@//g' "$CACHE/mauve/gnu/testlet/config.java.in" > "$TMP/mauve/gnu/testlet/config.java"
"$JDK/bin/javac" -nowarn -Xlint:none -proc:none -encoding UTF-8 -d "$TMP/classes" \
  -cp "$TMP/classes" -sourcepath "$TMP/mauve:$CACHE/mauve" "$ROOT/scripts/mauve/MauveRunner.java" "${M[@]}" \
  2>&1 | { grep -v '^Note: ' || true; }

cp -r "$TMP/classes/." "$OUT/"
echo "$(find "$TMP/classes" -name '*.class' | wc -l) classes in $OUT"
