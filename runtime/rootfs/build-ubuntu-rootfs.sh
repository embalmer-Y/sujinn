#!/usr/bin/env bash
# Build a Ubuntu 24.04 arm64 rootfs tarball for the tawcroot R1 experiment.
#
# The result is intentionally kept under target/ (gitignored): it is a
# generated runtime artifact, not source. The engine binary is copied from
# target/release/sujinnd and built if missing.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
UBUNTU_VERSION="${UBUNTU_VERSION:-24.04.5}"
BASE_URL="${UBUNTU_BASE_URL:-https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release}"
CACHE="${SUJINN_ROOTFS_CACHE:-$HOME/.cache/sujinn/ubuntu-base}"
TARBALL="ubuntu-base-${UBUNTU_VERSION}-base-arm64.tar.gz"
OUT="${SUJINN_ROOTFS_OUT:-$REPO_DIR/target/sujinn-rootfs-ubuntu-${UBUNTU_VERSION}.tar.gz}"

mkdir -p "$CACHE"
if [ ! -f "$CACHE/$TARBALL" ]; then
    python3 - "$BASE_URL/SHA256SUMS" "$CACHE/SHA256SUMS" "$BASE_URL/$TARBALL" "$CACHE/$TARBALL" <<'PY'
import sys, urllib.request
for url, path in [(sys.argv[1], sys.argv[2]), (sys.argv[3], sys.argv[4])]:
    print("downloading", url, flush=True)
    urllib.request.urlretrieve(url, path)
PY
fi

python3 - "$CACHE/SHA256SUMS" "$CACHE/$TARBALL" "$TARBALL" <<'PY'
import hashlib, sys
sums = open(sys.argv[1]).read().splitlines()
entry = next((line for line in sums if line.split() and line.split()[-1].lstrip("*") == sys.argv[3]), None)
if entry is None:
    raise SystemExit("checksum entry missing")
want = entry.split()[0]
got = hashlib.sha256(open(sys.argv[2], "rb").read()).hexdigest()
print("sha256", got)
if got != want:
    raise SystemExit(f"checksum mismatch: want {want}, got {got}")
PY

ROOTFS="$CACHE/rootfs-$UBUNTU_VERSION"
rm -rf "$ROOTFS"
mkdir -p "$ROOTFS"
tar -xzf "$CACHE/$TARBALL" -C "$ROOTFS"

BIN="$REPO_DIR/target/release/sujinnd"
if [ ! -x "$BIN" ]; then
    (cd "$REPO_DIR" && cargo build --release -p sujinn-server --bin sujinnd)
fi
MCP="$REPO_DIR/target/release/sujinn-mcp"
if [ ! -x "$MCP" ]; then
    (cd "$REPO_DIR" && cargo build --release -p sujinn-mcp)
fi
TOOLS_MCP="$REPO_DIR/target/release/sujinn-tools-mcp"
if [ ! -x "$TOOLS_MCP" ]; then
    (cd "$REPO_DIR" && cargo build --release -p sujinn-mcp --bin sujinn-tools-mcp)
fi
GATEWAY="$REPO_DIR/target/release/sujinn-gateway"
if [ ! -x "$GATEWAY" ]; then
    (cd "$REPO_DIR" && cargo build --release -p sujinn-gateway)
fi

mkdir -p "$ROOTFS/opt/sujinn/bin" "$ROOTFS/var/lib/sujinn" \
    "$ROOTFS/var/lib/sujinn/workspace" \
    "$ROOTFS/dev" "$ROOTFS/proc" "$ROOTFS/sys" "$ROOTFS/root" "$ROOTFS/tmp"
install -m 755 "$BIN" "$ROOTFS/opt/sujinn/bin/sujinnd.real"
install -m 755 "$REPO_DIR/runtime/rootfs/start-sujinnd.sh" "$ROOTFS/opt/sujinn/bin/sujinnd"
install -m 755 "$GATEWAY" "$ROOTFS/opt/sujinn/bin/sujinn-gateway"

# Task orchestration probes every workspace with `git rev-parse` and uses git
# for worktrees/commits. The Ubuntu base image has no git; copy the pinned
# development host's git (same Ubuntu 24.04/arm64 ABI) and its helpers.
# Product rootfs provisioning must install a verified git package instead.
if [ -x /usr/bin/git ]; then
    install -D -m 755 /usr/bin/git "$ROOTFS/usr/bin/git"
    if [ -d /usr/lib/git-core ]; then
        rm -rf "$ROOTFS/usr/lib/git-core"
        cp -a /usr/lib/git-core "$ROOTFS/usr/lib/git-core"
    fi
    if [ -d /usr/share/git-core ]; then
        rm -rf "$ROOTFS/usr/share/git-core"
        cp -a /usr/share/git-core "$ROOTFS/usr/share/git-core"
    fi
fi

# Ubuntu base does not include ca-certificates. reqwest (used by the engine)
# refuses to construct its client without system roots, so put a CA bundle
# in the image. A release rootfs builder (mmdebstrap) should install the
# ca-certificates package instead of copying this host file.
CA_BUNDLE="${CA_BUNDLE:-/etc/ssl/certs/ca-certificates.crt}"
if [ -f "$CA_BUNDLE" ]; then
install -D -m 644 "$CA_BUNDLE" "$ROOTFS/etc/ssl/certs/ca-certificates.crt"
fi

# DSH is a Node application. The current development phone already has pinned
# Node 24.22.3 and DSH 0.3.0-rc.2 under /opt; copy them into the guest rootfs
# for the DSH-lead experiment. Product rootfs provisioning must install pinned,
# checksummed releases instead of copying host directories.
NODE_DIR="${NODE_DIR:-/opt/node}"
DSH_DIR="${DSH_DIR:-/opt/dsh}"
if [ -d "$NODE_DIR" ]; then
    rm -rf "$ROOTFS/opt/node"
    cp -a "$NODE_DIR" "$ROOTFS/opt/node"
fi
if [ -d "$DSH_DIR" ]; then
    rm -rf "$ROOTFS/opt/dsh"
    cp -a "$DSH_DIR" "$ROOTFS/opt/dsh"
fi
if [ -f /usr/local/bin/dsh ]; then
    install -D -m 755 /usr/local/bin/dsh "$ROOTFS/usr/local/bin/dsh"
fi
if [ -e /usr/local/bin/node ]; then
    cp -a /usr/local/bin/node "$ROOTFS/usr/local/bin/node"
fi
if [ -d /root/.dsh/profiles/acp ]; then
    mkdir -p "$ROOTFS/root/.dsh/profiles"
    rm -rf "$ROOTFS/root/.dsh/profiles/acp"
    cp -a /root/.dsh/profiles/acp "$ROOTFS/root/.dsh/profiles/acp"
fi

# Companion used by the DSH lead later; also silences the lead's missing-MCP
# warning during the stub-lead R1-A gate.
install -m 755 "$MCP" "$ROOTFS/opt/sujinn/bin/sujinn-mcp"
install -m 755 "$TOOLS_MCP" "$ROOTFS/opt/sujinn/bin/sujinn-tools-mcp"

mkdir -p "$(dirname "$OUT")"
# App-private data on Android rejects hardlink creation from runas_app
# (LinkPermission denied), so store hardlinked files as copies. Symlinks
# are kept; toybox tar extracts relative and absolute symlinks correctly
# once the archive contains no hardlink entries.
tar --hard-dereference -C "$ROOTFS" -czf "$OUT" .
ls -lh "$OUT"
sha256sum "$OUT"
