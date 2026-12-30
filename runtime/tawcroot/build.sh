#!/usr/bin/env bash
# Build libtawcroot.so for Android arm64-v8a from a pinned tawc checkout.
#
# Requires an Android NDK with a host toolchain for this machine. On Linux
# aarch64 only NDK 31.0.16996043 (r31-beta1) provides prebuilt/linux-arm64
# at the time of writing; NDK 28.2 and older Linux packages are x86_64 only.
#
# Upstream tawcroot/build.sh hardcodes prebuilt/linux-x86_64. We keep the
# upstream source unmodified by pointing ANDROID_NDK_HOME at a small bridge
# tree whose linux-x86_64 entry is a symlink to the real host prebuilt dir.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
TAWC_COMMIT="${TAWC_COMMIT:-a49a4075228f4801dadc1eee584aed33fe8ea4ce}"
TAWC_CACHE="${TAWC_CACHE:-$HOME/.cache/sujinn/tawc}"
TAWC_SRC="$TAWC_CACHE/src"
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

PREBUILT="$NDK/toolchains/llvm/prebuilt/$HOST_TAG"
[ -x "$PREBUILT/bin/llvm-ar" ] || {
    echo "ERROR: NDK $NDK has no $HOST_TAG host toolchain at $PREBUILT" >&2
    exit 1
}

if [ ! -d "$TAWC_SRC/.git" ]; then
    mkdir -p "$TAWC_CACHE"
    git init -q "$TAWC_SRC"
    git -C "$TAWC_SRC" remote add origin https://github.com/wmww/tawc.git
    git -C "$TAWC_SRC" fetch --depth 1 --filter=blob:none origin "$TAWC_COMMIT"
    git -C "$TAWC_SRC" sparse-checkout init --cone
    git -C "$TAWC_SRC" sparse-checkout set tawcroot scripts
    git -C "$TAWC_SRC" checkout -q FETCH_HEAD
fi

actual="$(git -C "$TAWC_SRC" rev-parse HEAD)"
if [ "$actual" != "$TAWC_COMMIT" ]; then
    echo "ERROR: $TAWC_SRC is at $actual, expected $TAWC_COMMIT" >&2
    exit 1
fi

mkdir -p "$TAWC_SRC/deps"
if [ ! -f "$TAWC_SRC/deps/deps.list" ]; then
    git -C "$TAWC_SRC" show HEAD:deps/deps.list > "$TAWC_SRC/deps/deps.list"
fi

BRIDGE="$TAWC_CACHE/ndk-bridge"
rm -rf "$BRIDGE"
mkdir -p "$BRIDGE/toolchains/llvm/prebuilt"
ln -s "$PREBUILT" "$BRIDGE/toolchains/llvm/prebuilt/linux-x86_64"

ANDROID_NDK_HOME="$BRIDGE" "$TAWC_SRC/tawcroot/build.sh" --abi=aarch64

OUT="$REPO_DIR/apps/android/app/src/main/jniLibs/arm64-v8a"
install -D -m 755 "$TAWC_SRC/build/tawcroot-aarch64/libtawcroot.so" "$OUT/libtawcroot.so"
sha256sum "$OUT/libtawcroot.so"
