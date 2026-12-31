#!/usr/bin/env bash
# R1-B2 device gate: assumes the App is running the engine and the workspace
# was seeded by build-ubuntu-rootfs.sh. Uses adb forward + the Node driver.
set -euo pipefail

REPO_DIR="$(cd "$(dirname "$0")/../.." && pwd)"
PKG="${PKG:-com.sujinn.app}"
LOCAL_PORT="${LOCAL_PORT:-18787}"

adb forward --remove "tcp:$LOCAL_PORT" >/dev/null 2>&1 || true
adb forward "tcp:$LOCAL_PORT" "tcp:8787" >/dev/null
TOKEN="$(adb shell "run-as $PKG cat files/rootfs-ubuntu/var/lib/sujinn/run/sujinnd.json" |
    python3 -c 'import sys,json; print(json.load(sys.stdin)["auth_token"])')"

SUJINN_SERVER="ws://127.0.0.1:$LOCAL_PORT/rpc" \
SUJINN_TOKEN="$TOKEN" \
TASK_CWD="/var/lib/sujinn/workspace" \
    node "$REPO_DIR/runtime/rootfs/verify-worker-task.mjs" | tee /tmp/sujinn-r1-b2-verify.log

adb shell "run-as $PKG cat files/rootfs-ubuntu/var/lib/sujinn/workspace/done.txt" > /tmp/sujinn-r1-b2-done.txt
if ! grep -q 'done by sujinn fixed tool' /tmp/sujinn-r1-b2-done.txt; then
    echo "ERROR: done.txt does not contain expected content" >&2
    cat /tmp/sujinn-r1-b2-done.txt >&2
    exit 1
fi
echo "deliverable: $(cat /tmp/sujinn-r1-b2-done.txt)"
echo "R1-B2 worker task gate: PASS"
