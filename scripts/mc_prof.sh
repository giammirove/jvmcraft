#!/bin/bash
# mc_prof.sh BIN TAG [hs] — profile the MC 26.4.1 server tick thread with a
# survival dig session, on a scratch copy of local/minecraft/server/world (never the user's server),
# or on a new world if there is none. `make minecraft` downloads the server.
#
#   BIN   jvmcraft binary (ignored for `hs`)
#   TAG   name of this run: scratch dir /tmp/mc_TAG holds server.log,
#         bot.txt (mcbot RESULT line) and perf.data
#   hs    run the HotSpot -Xint reference instead of jvmcraft
#
# Timeline: server boots → bot joins and digs (--stay 60 --break 8 --survival)
# → 25 s after the bot starts, perf records user-space instructions of the
# "Server thread" for 20 s → server is killed (only the pid this script
# started). The RCON password is random per run and never printed.
#
# Env: VM_OPTIONS: more options for jvmcraft, as -Xint,
#      HS_FLAGS (-Xint): how HotSpot runs, for `hs`,
#      PROF_DELAY (25), PROF_WINDOW (20), BOT_STAY (60), PERF_EVENT (instructions:u),
#      PRE_WINDOW_CMD / POST_WINDOW_CMD: run right before/after the window
#      (e.g. touch/rm a counter gate file).
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$1"; TAG="$2"; MODE="${3:-jc}"
DELAY="${PROF_DELAY:-25}"; WINDOW="${PROF_WINDOW:-20}"; STAY="${BOT_STAY:-60}"
EVENT="${PERF_EVENT:-instructions:u}"
if [ "$MODE" = hs ]; then PORT=25597; RPORT=25594; else PORT=25596; RPORT=25593; fi

JAR="$ROOT/local/minecraft/server.jar" WORLD="$ROOT/local/minecraft/server/world"
[ -f "$JAR" ] || { echo "$JAR is missing: make minecraft downloads it"; exit 1; }

D="/tmp/mc_$TAG"
rm -rf "$D"; mkdir -p "$D/logs"; chmod 700 "$D"   # holds the RCON password
if [ -d "$WORLD" ]; then cp -r "$WORLD" "$D/world"; rm -f "$D/world/session.lock"; fi
echo "eula=true" > "$D/eula.txt"
PASS="$(head -c 24 /dev/urandom | base64 | tr -dc 'A-Za-z0-9')"
cat > "$D/server.properties" <<EOF
server-port=$PORT
online-mode=false
white-list=false
enforce-secure-profile=false
gamemode=survival
force-gamemode=true
spawn-protection=0
enable-rcon=true
rcon.port=$RPORT
rcon.password=$PASS
level-name=world
view-distance=10
EOF

cd "$D"
if [ "$MODE" = hs ]; then
  "$ROOT/runtime/openjdk-25/bin/java" ${HS_FLAGS:--Xint} -jar "$JAR" --nogui \
    > "$D/server.log" 2>&1 < /dev/null &
else
  # shellcheck disable=SC2086
  "$BIN" -Xmx1536m ${VM_OPTIONS:-} -jar "$JAR" --nogui > "$D/server.log" 2>&1 < /dev/null &
fi
SPID=$!
trap 'kill $SPID 2>/dev/null' EXIT

for _ in $(seq 1 900); do
  # Never let a scratch server sit on another port (e.g. the user's 25565).
  if grep -q 'Starting Minecraft server on' "$D/server.log" 2>/dev/null \
     && ! grep -q "Starting Minecraft server on \*:$PORT\$" "$D/server.log"; then
    echo "server ignored server.properties: $(grep -o 'Starting Minecraft server on .*' "$D/server.log")"; exit 1
  fi
  grep -q 'Done ([0-9.]*s)' "$D/server.log" 2>/dev/null && break
  kill -0 $SPID 2>/dev/null || { echo "server died during boot"; tail -20 "$D/server.log"; exit 1; }
  sleep 1
done
grep -q 'Done ([0-9.]*s)' "$D/server.log" || { echo "server boot timeout"; exit 1; }
echo "boot: $(grep -o 'Done ([0-9.]*s)' "$D/server.log")"

MCBOT_RCON_PASS="$PASS" python3 -I "$ROOT/scripts/mcbot.py" --port $PORT --rcon $RPORT \
  --stay "$STAY" --break 8 --survival --quiet > "$D/bot.txt" 2>&1 &
BPID=$!
sleep "$DELAY"
TID="$(ps -L -o tid=,comm= -p $SPID | awk '$2=="Server" && $3=="thread" {print $1; exit}')"
[ -n "$TID" ] || { echo "no Server thread"; exit 1; }
${PRE_WINDOW_CMD:+bash -c "$PRE_WINDOW_CMD"}
perf record -q -e "$EVENT" -t "$TID" -o "$D/perf.data" -- sleep "$WINDOW" 2>/dev/null
${POST_WINDOW_CMD:+bash -c "$POST_WINDOW_CMD"}
# The server's own tick statistics over the window (normalizes for how
# much work each run happened to do).
MCBOT_RCON_PASS="$PASS" python3 -I "$ROOT/scripts/mc_rcon.py" $RPORT "tick query" > "$D/tick.txt" 2>&1
wait $BPID
kill $SPID 2>/dev/null; wait $SPID 2>/dev/null; trap - EXIT

L="$D/server.log"
echo "errors: $(grep -ciE 'error|exception' "$L")  joined: $(grep -c 'joined the game' "$L")  native_miss: $(grep -c NATIVE_MISS "$L")"
echo "bot: $(grep RESULT "$D/bot.txt" | tail -1)"
echo "tick-thread $EVENT in ${WINDOW}s: $(perf report -i "$D/perf.data" --stdio 2>/dev/null | awk '/^# Event count/ {n += $NF} END {printf "%d", n}')"
echo "tick query: $(tr '\n' ' ' < "$D/tick.txt" | cut -c1-300)"
