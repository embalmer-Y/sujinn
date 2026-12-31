#!/bin/bash
# Development-only wrapper for the R1 phone experiment.
#
# It starts a local sujinn mock model gateway (no paid API calls), seeds a
# dummy bearer key, and execs the real engine. This lets the already-installed
# App start the gateway without an APK update. Product code must replace this
# with a real model-gateway/task-token flow and must not ship a dummy secret.
set -e

export HOME=/root
export SUJINN_DSH_BIN=/usr/local/bin/dsh
export SUJINN_TOOLS_MCP_BIN=/opt/sujinn/bin/sujinn-tools-mcp
ADMIN_TOKEN="sujinn-dev-admin-$(cat /proc/sys/kernel/random/uuid 2>/dev/null || date +%s%N)"
TOKEN_FILE=/var/lib/sujinn/gateway-admin-token
if [ -f "$TOKEN_FILE" ]; then
    ADMIN_TOKEN="$(cat "$TOKEN_FILE")"
else
    printf '%s' "$ADMIN_TOKEN" > "$TOKEN_FILE"
    chmod 600 "$TOKEN_FILE"
fi
export SUJINN_GATEWAY_ADMIN_TOKEN="$ADMIN_TOKEN"
export SUJINN_GATEWAY_BASE_URL=http://127.0.0.1:8788
export SUJINN_GATEWAY_MODEL=sujinn-dev
export SUJINN_TASK_BUDGET_TOKENS=40305
export SUJINN_LEAD_BUDGET_TOKENS=1000000
export SUJINN_DSH_GATEWAY_URL=http://127.0.0.1:8788/v1
export SUJINN_DSH_GATEWAY_MODEL=sujinn-dev
export SUJINN_DSH_GATEWAY_API_KEY_ENV=SUJINN_GATEWAY_KEY
export SUJINN_DSH_GATEWAY_PROVIDER=sujinn-gateway

mkdir -p /var/lib/sujinn/secrets
printf '%s' 'sujinn-dev-gateway-key' > /var/lib/sujinn/secrets/SUJINN_GATEWAY_KEY
chmod 600 /var/lib/sujinn/secrets/SUJINN_GATEWAY_KEY

if ! (echo > /dev/tcp/127.0.0.1/8788) 2>/dev/null; then
    /opt/sujinn/bin/sujinn-gateway \
        --listen 127.0.0.1:8788 \
        --model sujinn-dev \
        --usage-db /var/lib/sujinn/gateway-usage.db \
        --mock-tool-name mcp__sujinn-tools__file_write \
        --mock-tool-args '{"path":"done.txt","content":"done by sujinn fixed tool"}' \
        --mock-tool-requires-offer \
        --require-task-tokens \
        >/var/lib/sujinn/gateway.log 2>&1 &
    for _ in $(seq 1 50); do
        if (echo > /dev/tcp/127.0.0.1/8788) 2>/dev/null; then
            break
        fi
        sleep 0.1
    done
fi

exec /opt/sujinn/bin/sujinnd.real "$@"
