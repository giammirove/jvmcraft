#!/usr/bin/env bash
# Run the whole test suite (the unit tests, and each of tests/*.rs) as N independent
# processes each (serial inside, as with --test-threads=1) and compare the failures with a baseline list.
# usage: scripts/test_shards.sh TAG [SHARDS=4] [BASELINE_FAILS=none]
# Exit status 1 if a test fails that isn't in the baseline, or a process doesn't finish.
# CARGO_ARGS: more arguments for the build, like "--target-dir DIR".
# JDK: 25, or 23 for the class library that the tests were written with.
# VM_OPTIONS: for jvmcraft in each test, as -Xint.
set -u
cd "$(dirname "$0")/.."
tag=$1; n=${2:-4}; base=${3:-/dev/null}
out=/tmp/jctests/$tag; mkdir -p "$out"; rm -f "$out"/shard_*
case ${JDK:-25} in
  25) JMODS=$PWD/runtime/java_modules-25 JHOME=$PWD/runtime/openjdk-25;;
  23) JMODS=$PWD/runtime/java_modules JHOME=$PWD/runtime/openjdk;;
  *) echo "JDK=$JDK: 23 or 25"; exit 2;;
esac
export JMODS JHOME
# shellcheck disable=SC2086
mapfile -t bins < <(CARGO_TERM_COLOR=never cargo test --release --offline --no-run ${CARGO_ARGS:-} 2>&1 | tee "$out/build.log" \
      | sed -n 's/^ *Executable .*(\(.*\))$/\1/p')
[ -x "${bins[0]:-}" ] || { grep -A9 '^error' "$out/build.log" || tail -n 20 "$out/build.log"; echo "build failed"; exit 1; }
: >"$out/all.txt"
for b in "${!bins[@]}"; do
  bin=${bins[b]}
  # Round-robin, so that neighbouring slow tests spread over the shards.
  "$bin" --list 2>/dev/null | sed -n 's/: test$//p' | tee -a "$out/all.txt" \
    | awk -v n="$n" -v o="$out/shard_$b" '{ print > (o "_" (NR % n) ".txt") }'
  for f in "$out/shard_${b}"_*.txt; do
    mapfile -t names <"$f"
    timeout "${SHARD_TIMEOUT:-300}" "$bin" --test-threads=1 --exact "${names[@]}" >"${f%.txt}.log" 2>&1 &
  done
done
wait
grep -h '^test result' "$out"/shard_*.log
bad=0
for f in "$out"/shard_*.log; do
  grep -q '^test result' "$f" || { bad=1; echo "$f did not finish:"; tail -5 "$f" | cut -c1-300; }
done
cat "$out"/shard_*.log | awk '/^failures:$/ {f=1; next} /^test result/ {f=0} f && /^    [a-zA-Z_0-9]+(::[a-zA-Z_0-9]+)*$/ {print $1}' | sort -u >"$out/fails.txt"
echo "tests: $(wc -l <"$out/all.txt")  failed: $(wc -l <"$out/fails.txt")"
new=$(comm -13 "$base" "$out/fails.txt")
[ -z "$new" ] || { bad=1; echo "new failures (output in $out):"; echo "$new"; }
[ "$base" = /dev/null ] || { echo "no longer failing:"; comm -23 "$base" "$out/fails.txt"; }
exit $bad
