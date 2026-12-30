#!/usr/bin/env bash
# Build the tiny static guest programs used by the tawcroot smoke screen.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
ANDROID_HOME="${ANDROID_HOME:-/opt/android-sdk}"

find_ndk() {
    if [ -n "${ANDROID_NDK_HOME:-}" ]; then
        printf '%s\n' "$ANDROID_NDK_HOME"
        return
    fi
    local candidate
    for candidate in "$ANDROID_HOME"/ndk/*; do
        [ -d "$candidate" ] || continue
        if [ -d "$candidate/toolchains/llvm/prebuilt/linux-arm64" ] ||
           [ -d "$candidate/toolchains/llvm/prebuilt/linux-x86_64" ]; then
            printf '%s\n' "$candidate"
        fi
    done | sort -V | tail -1
}

NDK="$(find_ndk)"
[ -n "$NDK" ] || { echo "ERROR: no Android NDK found under $ANDROID_HOME/ndk" >&2; exit 1; }

case "$(uname -m)" in
    aarch64|arm64) HOST_TAG=linux-arm64 ;;
    x86_64|amd64)  HOST_TAG=linux-x86_64 ;;
    *) echo "ERROR: unsupported host architecture: $(uname -m)" >&2; exit 1 ;;
esac

CC="$NDK/toolchains/llvm/prebuilt/$HOST_TAG/bin/aarch64-linux-android29-clang"
[ -x "$CC" ] || { echo "ERROR: missing compiler: $CC" >&2; exit 1; }

OUT="$REPO_DIR/apps/android/app/src/main/assets/rootfs/bin"
mkdir -p "$OUT"
for name in hello hold; do
    "$CC" -O2 -nostdlib -static -fno-stack-protector -fno-pie \
        -Wl,-e,_start -Wl,--build-id=none \
        -o "$OUT/$name" "$REPO_DIR/runtime/guest-hello/$name.c"
    chmod 644 "$OUT/$name"
done
ls -l "$OUT"
