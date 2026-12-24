#!/bin/bash
# Runs the Minecraft server in local/minecraft/server. The first time, it also downloads JDK 25 and
# the server (Mojang's, never committed) and accepts the EULA. Another version: put its jar at
# local/minecraft/server.jar.
#
# usage: ./run_minecraft.sh [OPTIONS]         as for java: -Xmx4g (the default is 1536m), -Xint
#   JVMCRAFT_FEATURES="progress-logging ..."  cargo features, besides the default ones

VERSION=26.4.1
# From https://piston-meta.mojang.com/mc/game/version_manifest_v2.json
SERVER_JAR_SHA1=20079a472e74225dc17f924ae69eb7710b372f58

ROOT="$(cd "$(dirname "$0")" && pwd)"
cd "$ROOT" || exit

# Minecraft 26.x is compiled for Java 25, and reads its own classes with java.lang.classfile,
# which in older class libraries rejects them.
if [ ! -d runtime/java_modules-25/java.base ]; then
  scripts/setup-jdk.sh 25 || exit
fi

# The server keeps its world, settings and logs in the directory where it is started.
SERVER_DIR="$ROOT/local/minecraft/server"
JAR="$ROOT/local/minecraft/server.jar"
mkdir -p "$SERVER_DIR"
if [ ! -f "$JAR" ]; then
  echo "Downloading the Minecraft server $VERSION"
  curl -fL --progress-bar "https://piston-data.mojang.com/v1/objects/$SERVER_JAR_SHA1/server.jar" -o "$JAR.part" || exit
  if [ "$( (sha1sum "$JAR.part" 2>/dev/null || shasum "$JAR.part") | cut -d' ' -f1)" != "$SERVER_JAR_SHA1" ]; then
    echo "The download is damaged: $JAR.part"; exit 1
  fi
  mv "$JAR.part" "$JAR"
fi
if [ ! -f "$SERVER_DIR/eula.txt" ]; then
  echo "Accepting the Minecraft EULA (https://aka.ms/MinecraftEULA)"
  echo "eula=true" > "$SERVER_DIR/eula.txt"
fi

cargo build --release --features "${JVMCRAFT_FEATURES:-progress-logging}" || exit

# World generation has about 520 MB alive: with a limit near that, the collector would run all the time.
cd "$SERVER_DIR" || exit
exec "$ROOT/target/release/jvmcraft" -Xmx1536m "$@" -jar "$JAR" --nogui
