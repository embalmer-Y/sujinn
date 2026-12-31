#!/usr/bin/env bash
# Push the generated Ubuntu rootfs into a debug app's private files dir and
# extract it with Android's toybox tar. Developer transition aid; the product
# must provision a rootfs from a signed/verified package instead.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
TAR="${1:-$REPO_DIR/target/sujinn-rootfs-ubuntu-24.04.5.tar.gz}"
PKG="${2:-com.sujinn.app}"
REMOTE="/data/local/tmp/sujinn-rootfs.tar.gz"

[ -f "$TAR" ] || { echo "ERROR: rootfs tarball not found: $TAR" >&2; exit 1; }
adb shell "run-as $PKG id >/dev/null"
adb shell am force-stop "$PKG"
adb push "$TAR" "$REMOTE"
adb shell "run-as $PKG sh -c 'rm -rf files/rootfs-ubuntu && mkdir -p files/rootfs-ubuntu && tar -xzf $REMOTE -C files/rootfs-ubuntu'"
adb shell "run-as $PKG sh -c 'test -x files/rootfs-ubuntu/bin/bash && test -x files/rootfs-ubuntu/usr/bin/git && test -x files/rootfs-ubuntu/opt/sujinn/bin/sujinnd && test -x files/rootfs-ubuntu/opt/sujinn/bin/sujinnd.real && test -x files/rootfs-ubuntu/opt/sujinn/bin/sujinn-gateway && test -f files/rootfs-ubuntu/opt/dsh/node_modules/@deepseek-ai/dsh/lib/bin.js && ls -l files/rootfs-ubuntu/opt/sujinn/bin/sujinnd'"
echo "rootfs installed at app files/rootfs-ubuntu"
