#!/bin/bash
# Installs the last release of JVMCraft, or updates it:
#   curl -fsSL https://giammirove.github.io/jvmcraft/install.sh | bash
# It goes to ~/.local/share/jvmcraft (or $JVMCRAFT_DIR), with a link in ~/.local/bin. Nothing needs root.
# JVMCRAFT_VERSION=0.2.0 takes that release.
set -euo pipefail

fail() { echo "install.sh: $*" >&2; exit 1; }

# A function, so that nothing runs if only a part of this file arrives.
main() {
    local repository=giammirove/jvmcraft
    local home=${JVMCRAFT_DIR:-$HOME/.local/share/jvmcraft} bin=$HOME/.local/bin
    [ "$(uname -s)-$(uname -m)" = Linux-x86_64 ] || fail "there are only builds for Linux x64; for others see https://github.com/$repository"
    for tool in curl tar xz sha256sum; do command -v $tool >/dev/null || fail "$tool is missing"; done
    [ ! -e "$home" ] || [ -x "$home/jvmcraft" ] || fail "$home exists, and isn't JVMCraft"

    # "latest" of GitHub leaves out pre-releases.
    local version=${JVMCRAFT_VERSION:-}
    if [ -z "$version" ]; then
        version=$(curl -fsSL "https://api.github.com/repos/$repository/releases?per_page=1" | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p')
        [ -n "$version" ] || fail "found no release"
    fi
    local name=jvmcraft-$version-linux-x64
    local url=${JVMCRAFT_URL:-https://github.com/$repository/releases/download/v$version}

    mkdir -p "$(dirname "$home")" "$bin"
    # Not local: the trap runs after main.
    work=$(mktemp -d "$home.XXXXXX")
    trap 'rm -rf "$work"' EXIT
    echo "JVMCraft $version"
    curl -fL --progress-bar "$url/$name.tar.xz" -o "$work/$name.tar.xz"
    curl -fsSL "$url/$name.tar.xz.sha256" -o "$work/$name.tar.xz.sha256"
    (cd "$work" && sha256sum --quiet -c "$name.tar.xz.sha256") || fail "the download is damaged"
    tar -xJf "$work/$name.tar.xz" -C "$work"
    local missing
    missing=$(ldd "$work/$name/jvmcraft" 2>&1 | sed -n 's/^[[:space:]]*\(.*not found.*\)/\1/p')
    [ -z "$missing" ] || fail "your system lacks a library that JVMCraft needs (libffi 3.4, glibc 2.35 or later):"$'\n'"$missing"

    # The old one goes only when the new one is complete.
    [ ! -e "$home" ] || mv "$home" "$work/old"
    mv "$work/$name" "$home" || { [ ! -e "$work/old" ] || mv "$work/old" "$home"; fail "could not write $home"; }
    ln -sfn "$home/jvmcraft" "$bin/jvmcraft"
    "$home/jvmcraft" --version
    echo
    echo "For Minecraft, give your launcher this path as the Java executable:"
    echo "  $home/jvmcraft"
    case ":$PATH:" in *":$bin:"*) ;; *) echo "To start it as jvmcraft, add $bin to your PATH.";; esac
    echo "To remove it: rm -r \"$home\" \"$bin/jvmcraft\""
}

main
