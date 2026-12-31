#!/usr/bin/env bash
# R1-A stage gate: start Ubuntu 24.04 + sujinnd inside the app, then verify
# sujinnd_ready and the health endpoints through adb forward.
set -euo pipefail

PKG="${PKG:-com.sujinn.app}"
LOCAL_PORT="${LOCAL_PORT:-18787}"

adb shell am force-stop "$PKG"
adb logcat -c
adb shell am start -n "$PKG/.MainActivity" --ez autorun_engine true >/dev/null

READY=""
for _ in $(seq 1 60); do
    READY="$(adb logcat -d -s SujinnSmoke:I '*:S' 2>/dev/null | grep -F 'sujinnd_ready' | tail -1 || true)"
    [ -n "$READY" ] && break
    sleep 1
done

if [ -z "$READY" ]; then
    echo "ERROR: sujinnd_ready was not logged within 60s" >&2
    adb logcat -d -s SujinnSmoke:I '*:S' 2>/dev/null | tail -40 >&2 || true
    exit 1
fi

echo "ready log: $READY"
PORT="$(READY="$READY" python3 - <<'PY'
import json, os
raw = os.environ["READY"]
data = json.loads(raw[raw.find("{"):])
assert data.get("event") == "sujinnd_ready", data
print(data["port"])
PY
)"
echo "engine port: $PORT"

adb forward --remove "tcp:$LOCAL_PORT" >/dev/null 2>&1 || true
adb forward "tcp:$LOCAL_PORT" "tcp:$PORT" >/dev/null
python3 - "$LOCAL_PORT" <<'PY'
import json, sys, urllib.request
port = sys.argv[1]
for path in ("/api/health", "/api/ready"):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=5) as response:
        body = response.read().decode()
        print(path, response.status, body)
        assert response.status == 200
        if path == "/api/health":
            assert json.loads(body).get("status") == "ok"
        else:
            assert body == "ready"
PY

echo "--- engine metadata (token hidden) ---"
adb shell "run-as $PKG cat files/rootfs-ubuntu/var/lib/sujinn/run/sujinnd.json" 2>/dev/null |
    python3 -c 'import sys,json; d=json.load(sys.stdin); print({k:d.get(k) for k in ("pid","bind","port","socket","protocol","version")})'

echo "R1-A engine boot gate: PASS"
echo "engine is still running; stop with: adb shell am force-stop $PKG"
