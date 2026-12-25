# Orca 源码调研报告（stablyai/orca）

> 调研对象：`github.com/stablyai/orca`（公开仓库，MIT）。调研时间：2026-12-25（Asia/Shanghai）。
> 调研方式：GitHub REST API（未认证，只取目录树）+ `cdn.jsdelivr.net/gh/stablyai/orca@main`（取文件原文；本环境 raw.githubusercontent.com 持续 503）。
> 本文件由 `orca-research` 子代理维护；只读调研，未改动 sujinn 仓库其他文件。
> 状态：第 1–7 节已基于源码原文完成（API 配额恢复后已补齐 worktree / rpc-contract / acp / orchestration / managed-server / ssh / agent-hooks / native-chat / agent-launch / jsonl-rpc / mobile / native / resources 等目录树，并补读关键源码）；第 8 节为按价值排序的移植清单。仍标「未验证」的条目见第 9 节。
> 所有路径为仓库内相对路径；代码摘录均为原文（每段 ≤30 行），省略处用 `// …` 标出。

## 0. 结论速览

- 仓库公开、MIT、默认分支 `main`、约 6.18 GB；**main HEAD = `3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c`**（2026-12-25T06:59:11Z）。
- 不是 `apps/*`+`packages/*` 的 monorepo，而是「根 Electron 应用 + 少量 pnpm workspace 包 + 独立 mobile / cloud / docs-site 工作区」。
- **server/client 已经分离**：核心是 `OrcaRuntimeService`（`src/main/runtime/orca-runtime.ts`），它在一台机器上拥有 projects / workspaces / terminals / agents，只回答**一套 RPC 协议**。桌面 Electron main 与无头服务端 `orcad` 都内嵌同一个 runtime；Windows、CLI、手机、其他电脑都是它的客户端（`docs/ARCHITECTURE.md` 原文）。
- 协议不是 HTTP REST，而是 **JSON 请求/响应（可流式多响应）**，跑在三种传输上：本地 Unix socket / named pipe（NDJSON）、WebSocket（`ws://`，同端口顺带发 Web 客户端静态文件）、以及云端 Relay（两端各自 outbound WebSocket，由 relay 拼接帧）。
- **不用 TLS**：明文 `ws://` + 应用层 E2EE（tweetnacl X25519，v2 用 AES-256-GCM）+ 每设备 token。源码注释明说原因：React Native 无法固定自签证书。
- 配对 = pairing URL / 二维码（access link）；token 在磁盘上只存 SHA-256；单次配对票据 10 分钟窗口内可换成客户端自生成的 token。
- 默认端口 `DEFAULT_WS_PORT = 6768`，默认绑 `127.0.0.1`；`--bind` 只接受字面 IP；`orca serve` 默认只接受 loopback / LAN / Tailscale 源地址，公网需 `--allow-public`。
- 远程有三种形态：`ssh:<target>`（客户端直连 SSH）、`runtime:<environmentId>`（Remote Orca Server，跑 orcad）、per-workspace 云 VM（recipe VM，SSH target 前缀 `runtime-ssh-`）。
- DeepSeek Harness 适配走 **ACP**：`dsh --profile acp`（`src/main/dsh/dsh-acp-launch-spec.ts` + `src/main/acp/**`），通过 Cordis `--patch` 插件注入 systemPrompt / sandboxPolicy / approval，并禁用 DSH 自带 permission 插件；会话恢复优先 `session/resume`，转录从 `<dshHome>/sessions/<encoded-cwd>/<session-id>/session*.jsonl` 导入。
- 编排实体：Run → Task → Dispatch → Worker，外加 Message（agent mail）、gate（决策闸）、ask；每个 `orchestration.*` 方法必须带 access 声明，变更用 mutation receipt + replay 保证幂等。
- 记忆 = 可读可编辑的 Markdown（`SOUL.md` / `MEMORY.md`）+ 行级类型化与保护规则；hooks = 装进各 agent 配置/补丁层的托管脚本（23 个 agent，含 dsh），通过本地端点 + token 回传。
- 许可证：根 `LICENSE` 为 MIT，版权人 **Lovecast Inc. (2026)**；顶层无 `NOTICE`；`docs/site/THIRD_PARTY_NOTICES.md` 声明 Geist 字体（OFL-1.1）与 heic-to/libheif/libde265（LGPL-3.0）。

## 1. 仓库结构

### 1.1 顶层条目（GitHub contents API，`ref=main`）

目录：`.claude`、`.github`、`.husky`、`Casks`、`cloud`、`config`、`docs`、`examples`、`mobile`、`native`、`resources`、`skills`、`src`、`tests`

文件：`.coderabbit.yaml`、`.gitattributes`、`.gitignore`、`.mcp.json`、`.oxfmtrc.json`、`.oxlintrc.json`、`AGENTS.md`、`LICENSE`、`README.md`、`components.json`、`electron.vite.config.ts`、`opencode.json`、`orca.yaml`、`package.json`、`pnpm-lock.yaml`、`pnpm-workspace.yaml`、`tsconfig.json`

`src/` 下：`src/main`（Electron main + runtime + orcad + daemon + 各 Agent 适配）、`src/renderer`（React UI）、`src/preload`、`src/cli`、`src/shared`（跨进程类型与纯逻辑，`#shared/*`）、`src/packages`（workspace 包，如 `@orca/process-host`）、`src/types`、`src/wsl-guest`。

### 1.2 main 分支 HEAD

- **HEAD commit SHA：`3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c`**
- 时间 2026-12-25T06:59:11Z；作者 Neil（`nwparker`）；GitHub 签名 `verified: true`
- 提交信息：`perf(wsl): group saved chats in one pass at startup (#81829)`；tree `da9dab2f41a1965c0ad5771a8fbd5df29fad815d`

### 1.3 工作区与构建系统

`pnpm-workspace.yaml`（原文要点）：

```yaml
packages:
  - native/windows-notifications
  - native/windows-power
  - native/windows-registry
  - native/windows-security
  - src/packages/*
# Exclude mobile’s independent workspace/lockfile: recursive discovery causes ERR_PNPM_UNUSED_PATCH.
```

- `mobile/`、`cloud/`、`docs/site/` 各自是独立 pnpm workspace（`cloud/README.md`：「This directory is an independent pnpm workspace inside the Orca monorepo」）。
- 根 `package.json`：`name: orca`、`version: 1.4.214`、`packageManager: pnpm@12.18.0`、`engines.node: 24`、`shamefullyHoist: true`、`minimumReleaseAge: 4320`。
- 入口：`bin.orca → ./out/cli/index.js`、`bin.orca-dev → config/scripts/development/launch/orca-dev.mjs`、`main → ./out/main/index.js`、`imports["#shared/*"] → ./src/shared/*.ts`、`desktopName: orca-ide.desktop`。
- 桌面：electron-vite（`electron.vite.config.ts`，main/preload/renderer）+ electron-builder（`config/electron-builder.config.cjs`）；Web 客户端由 renderer 投影（`build:web-from-renderer` → `config/scripts/development/web-client/project-renderer-web-client.mjs`）；移动端 Web 包 `config/scripts/build/mobile-web-app/`。
- CLI：`build:cli` → `config/scripts/cli-build/build-cli.mjs`（另有 `build:cli:bun-aot`）。
- **服务端/守护进程**：`build:orcad` → `config/scripts/orcad-distribution/prebuilds/build-orcad-node.mjs`；`build:orcad:bun` → `config/scripts/orcad-distribution/server-bundle/build-orcad-bun.mjs`；`build:orcad-template`、`build:orcad-prebuilds`、`build:desktop:daemon-jit`、`build:desktop:bun-aot`；冒烟 `smoke:orcad-terminal`、`smoke:serve-terminal`。
- 远程主机：`build:wsl-guest` → `config/scripts/remote-host-build/wsl-guest/build-wsl-guest.mjs`。
- 原生：Rust 组件（`lint:rust` / `test:rust` → `config/scripts/native-build/rust-clippy.mjs`）、`native/windows-*` 四个 workspace 包、`native/orca-terminal-host`（Rust PTY host）、`build:worktree-cow-clone`（worktree 的 CoW 克隆）。
- 测试：vitest 5.1.2，强制走 Bun（`config/scripts/test-runtime/execution-policy/run-vitest.mjs`）；E2E 用 Playwright（`tests/playwright.config.ts`）。
- 静态检查：oxlint / oxfmt / ast-grep / knip / react-doctor + 大量自研 ratchet 门禁（`config/scripts/static-analysis/ratchets/**`）。
- 关键运行时依赖：`@anthropic-ai/claude-agent-sdk`、`@orca/process-host`（workspace）、`node-pty`、`ssh2`、`ws`、`undici`、`tweetnacl`、`zod`、`smol-toml`、`yaml`、`jsonc-parser`、`@parcel/watcher`、`i18next`、`opencc-js`、`serve-sim`。
- 仓库 `AGENTS.md` 的「First Class Citizens」：跨平台（mac/linux/windows）、**Remote hosts（功能必须同时在本地和远程主机可用）**、Mobile、Folder Workspaces（不假设每个工作区都是 git worktree）。

### 1.4 进程划分（`docs/ARCHITECTURE.md` 原文归纳）

| 进程 | 拥有什么 | 入口 |
| --- | --- | --- |
| Electron main | 窗口、菜单、更新等 OS 集成；默认同时内嵌 runtime | `src/main/index.ts` |
| Backend | 受监督子进程；默认只算用量统计，`ORCA_DESKTOP_CORE_OWNER=backend` 时把整个桌面 runtime 搬进来 | `src/main/backend/backend-entry.ts`，由 `src/main/backend-desktop/` 监督 |
| Terminal daemon | 终端会话、scrollback、screen state；detached，终端在 app 重启后存活 | `src/main/daemon/daemon-entry.ts`（先读 `src/main/daemon/AGENTS.md`） |
| `orca-terminal-host` | 只管 PTY 句柄及其子进程（Rust）；打包了 `node-pty` 时它作后备 | `native/orca-terminal-host/` |
| **`orcad`** | 「The same runtime without Electron. `orca serve` runs it by default, except in the packaged macOS app, which normally stays on Electron」；Orca 也会把它装到 SSH 主机和 WSL 发行版里 | `src/main/orcad/launcher.ts` → `src/main/orcad/main.ts` |
| Preload | 类型化的 `window.api` 桥，无产品逻辑 | `src/preload/index.ts` |
| Renderer | React UI 与 store；Web 客户端是同一套 UI，`window.api` 在 `src/renderer/src/web/web-preload-api.ts` 里基于 runtime 连接重实现 | `src/renderer/src/main.tsx` |
| CLI | 解析参数、调用 runtime、打印结果 | `src/cli/index.ts` |
| Mobile | iOS/Android；与 runtime 配对，直连或经 relay | `mobile/` |
| Relay 等云服务 | 把手机的 outbound socket 与主机的配对并转发帧；`cloud/` 还含 push gateway 与 wire contract | `cloud/` |
| WSL guest scripts | 发行版内的小 Node 程序（如转发 agent hooks）；完整的发行版内服务端是 `orcad` | `src/wsl-guest/` |
| Native helpers | 文件监听（`orca-sidecar`）、computer use、Wayland 剪贴板等 | `native/` |

连接关系（原文 mermaid 图的文字化）：

```
renderer --- preload;  preload -- Electron IPC --> main;  preload -. MessagePort .-> backend
cli -- Unix socket / named pipe --> main
cli -- WebSocket --> orcad
main -- Unix socket / named pipe --> daemon --> ptyhost
main -- "WebSocket, direct or over an SSH / wsl.exe tunnel" --> orcad
mobile -- WebSocket on the LAN --> main
mobile -- WebSocket --> relay;  main -- outbound WebSocket --> relay;  orcad -- outbound WebSocket --> relay
```

「Where does X go?」表给出的归属规则（原文要点）：

- UI / CLI / 手机 / 其他电脑能要的东西 → **RPC 方法**：参数 schema 放 `src/shared/rpc-contract/`，方法放 `src/main/runtime/rpc/methods/`；`permission` 说明已配对客户端需要什么授权才能调，`share` 说明只有某个 agent 聊天权的 teammate 能否调（多数方法 spread `...notShared('workspace')`）。
- 手机能调的 RPC → 必须在 `src/main/runtime/rpc/server/runtime-rpc-mobile-method-routing.ts` 里有路由，**没有就拒绝**。
- projects / workspaces / terminals / agents 的行为 → `src/main/runtime/`（也在 `orcad` 里跑，**禁止 import electron**，CI 检查）。
- 只有桌面外壳能做的事 → `src/main/ipc/` + `src/preload/api/`。
- CLI 命令 → spec 在 `src/cli/specs/`，handler 在各域目录（如 `src/cli/bots/`），分组在 `src/cli/dispatch/handler-group-manifest.ts`，给 agent 的说明在 `src/cli/skills/guides/`。
- 安装/更新/连接远程服务器 → `src/main/managed-server/`（orcad 本身）、`src/main/ssh/`（SSH）、`src/main/wsl/`（WSL）。
- UI 调 runtime → `callRuntimeRpc`（`src/renderer/src/runtime/rpc/calls/runtime-rpc-call.ts`），目标可以是本地或远程 runtime。

端到端例子（原文）：`orca terminal send` → `src/cli/terminals/terminal-send.ts` 调 RPC `terminal.send` → `src/cli/runtime/connection/local-runtime-send.ts` 从 metadata 文件找到运行中的 runtime，`transport.ts` 写 Unix socket / named pipe → `runtime-rpc-lifecycle.ts` 开的 socket → `RpcDispatcher`（`src/main/runtime/rpc/dispatcher.ts`）→ `terminal-send-method.ts` → runtime → daemon → PTY host。原文补充：「A paired phone calls the same `terminal.send` over a WebSocket and joins at step 3」「With a remote server selected, the CLI's request goes over a WebSocket to that `orcad`, which runs steps 3 to 7 on its own machine」。

## 2. server/client 分离

### 2.1 服务端拥有什么

- **Runtime（`OrcaRuntimeService`，`src/main/runtime/orca-runtime.ts`，19.8 KB）**：projects、workspaces（含 worktree）、terminals、agents（会话、编排）、bots、automations、browser、files、source-control、speech、emulator 等。`src/main/runtime/` 下的子目录（已核对目录树）：`agent-conversations`、`agent-senders`、`agent-session`、`agent-state-rules`、`artifacts`、`browser`、`browser-host`、`client`、`concurrency`、`construction`、`desktop-browser-bridge`、`emulator`、`events`、`files`、`hosts`、`integrations`、`mobile-cloud-relay`、`mobile-desktop-relay`、`orchestration`、`project-context`、`push`、`repositories`、`rpc`、`session-construction`、`session-graph`、`session-lifecycle`、`session-tabs`、`sidebar-inputs`、`speech`、`terminal`、`view-facts`、`window-ownership`、`workspace-layout`、`workspaces`。
- **Terminal daemon**（`src/main/daemon/`）：终端会话、scrollback、screen state，detached 进程，app/服务端重启后终端仍在。
- **`orca-terminal-host`**（Rust）：PTY 句柄与子进程。
- **orcad 独有**（`src/main/orcad/`）：`serve-startup/`（参数、就绪、监督、端口策略）、`host-runtime/`（`orcad-entry`、`orcad-runtime-rpc` 等）、`host-lifecycle/`（managed stop、idle exit、supervisor channel）、`instance-lock/`（数据根实例锁、stale lock 回收）、`artifact-slots/`（Node/Bun 模板与预编译产物校验）、`updates/`（远程 updater、staging、team policy）、`credentials/`（secret store）、`daemon/`（daemon 监督）、`native-runtime/`（node-pty / Rust PTY 预检）、`browser-providers/`、`profile-state/`、`migration/`。
- **服务端状态文件**（userDataPath，即 `ORCA_USER_DATA`）：
  - `orca-runtime.json`（`PRIMARY_RUNTIME_METADATA_FILE`）：`{ runtimeId, pid, transports[], authToken, startedAt }`，Unix 下 mode 0600；CLI 靠它发现 runtime。
  - `orca-devices.json`：设备注册表，token 只存 SHA-256（`tokenHash` / `exchangeTokenHash`）。
  - E2EE keypair 文件（`E2EE_KEYPAIR_FILENAME`）：`{ v:1, publicKeyB64, secretKeyB64 }`。
  - WS 回退端口、网络源策略（`network-source-policy-store.ts`）、host descriptor 等。
- **服务端独有 RPC 上下文**（`RpcContext`，`src/main/runtime/rpc/core.ts`）：`pairing` / `pairingAdmin` / `deviceSelf` / `renewPhonePass` / `mobileRelayHosts` / `peerDesktops` / `delegatedMobileDevices` / `delegatedPhoneServerOffers` / `pairedDesktopMobileOffers` 等只对已认证设备开放。

### 2.2 传输与端点

| 传输 | 用途 | 关键文件 |
| --- | --- | --- |
| Unix socket / named pipe | 本地 CLI、桌面内部、sidecar | `src/main/runtime/rpc/transports/unix-socket-transport.ts`、`src/main/runtime/rpc/server/runtime-rpc-socket-start.ts`、`runtime-rpc-socket-metadata.ts` |
| WebSocket（`ws://`） | 手机、远程 CLI、其他电脑；同端口 HTTP 发 Web 客户端 | `src/main/runtime/rpc/transports/websocket/ws-transport.ts`、`node-websocket-lifecycle.ts`、`static-web-client-handler.ts`、`source-admission/*` |
| Relay | 手机 ⇄ 主机的云中转 | `src/main/runtime/rpc/transports/relay-transport.ts`、`relay-data-socket-opener.ts`、`cloud/` |

`src/main/runtime/rpc/transport.ts`（原文，全文 20 行）：

```ts
// Transports own connection lifecycle; RPC binds messages across Unix sockets, WebSockets and named pipes.
// Rich message context (abort signals, authenticated sockets) requires each concrete transport type.

// Unix per-request hooks: connection close aborts long polls; only opted-in long polls pay for keepalive timers.
export type RpcMessageContext = {
  signal: AbortSignal
  startKeepalive: () => void
  /** Stable id for this local socket connection, used to scope streaming subscriptions. */
  connectionId?: string
  /** Sends a binary frame over the local socket as an NDJSON base64 envelope. */
  sendBinary?: RpcBinarySender
}

export type RpcTransport = {
  start(): Promise<void>
  stop(): Promise<void>
}
```

**本地 socket（`unix-socket-transport.ts`）**：NDJSON，每行一个 JSON；Unix 端点 `chmod 0600`；帧上限 `MAX_LOCAL_RUNTIME_RPC_MESSAGE_BYTES`（注释写 1 MB）；30s idle 超时（有在途 dispatch 时挂起）；连接上限 `32 + AGENT_WAIT_LONG_POLL_CAP`；keepalive 行 `{"_keepalive":true}`；二进制帧 `{"ok":true,"binary":"<base64>"}`；只有 `browser.screencast` + `"stream": true` 走流式。

```ts
// Local Unix socket/named pipe RPC: NDJSON, 1-MB frames, 32 connections, Unix mode 0600 and 30s idle timeout suspended during dispatch.
// Own per-connection cancellation and opt-in long-poll keepalives.
import { createServer, type Server, type Socket } from 'node:net'
// …
const RUNTIME_RPC_SOCKET_IDLE_TIMEOUT_MS = 30_000
// Drop non-critical streaming binary frames when the local socket buffer backs up.
const UNIX_STREAM_BINARY_HIGH_WATER_BYTES = 512 * 1024
// …
// 32 baseline connections (16 shared long polls + 16 short RPCs) plus the separate agent-wait pool.
export const MAX_RUNTIME_RPC_CONNECTIONS = 32 + AGENT_WAIT_LONG_POLL_CAP
const DEFAULT_KEEPALIVE_INTERVAL_MS = 10_000
```

端点命名（`src/main/runtime/rpc/server/runtime-rpc-socket-metadata.ts`）：

```ts
// MUST match createRuntimeTransportMetadata's o-${pid}-${suffix}.sock naming; unit tests enforce parity.
export const RUNTIME_SOCKET_NAME_REGEX = /^o-(\d+)-[A-Za-z0-9_-]+\.sock$/
// …
  if (platform === 'win32') {
    return {
      kind: 'named-pipe',
      // Named pipes lack Unix chmod; use per-runtime suffixes to avoid stable, guessable endpoints.
      endpoint: `\\\\.\\pipe\\orca-${pid}-${endpointSuffix}`
    }
  }
  return {
    kind: 'unix',
    // Long userData paths overflow sun_path (EINVAL); relocate like the daemon socket.
    endpoint: resolveDaemonUnixSocketPath(userDataPath, `o-${pid}-${endpointSuffix}.sock`, platform)
  }
```

（`sweepOrphanedRuntimeSockets` 用 `process.kill(pid, 0)` 的 `ESRCH` 判断孤儿 socket 并删除。）

**WebSocket（`ws-transport.ts`）**：Node `http.createServer` + `ws` 的 `WebSocketServer({ server, maxPayload })`；有 `staticRoot` 时用 `createStaticWebClientHandler` 提供 Web 客户端，否则 404；TCP accept 阶段做源地址准入；升级后记录 peer 来源分类。

```ts
// WebSocket transport letting mobile clients reach the Orca runtime over LAN (ws://); auth is per-device tokens, and E2EE runs above this layer.
// …
// Allow many remote-desktop streams so stale ones cannot starve control RPCs.
const WEBSOCKET_TRANSPORT_MAX_CONNECTIONS = 128
// Bound pre-upgrade descriptors independently above the WS cap.
const WEBSOCKET_TRANSPORT_MAX_TCP_CONNECTIONS = WEBSOCKET_TRANSPORT_MAX_CONNECTIONS * 2

const PRE_AUTH_TIMEOUT_MS = 10_000

// Background phones leave half-opens without FIN; 15s probes plus consecutive misses bound ~2h OS cleanup to ~60s (STA-3320).
const HEARTBEAT_INTERVAL_MS = 15_000
```

```ts
    // Without an HTTP request listener, plain HTTP hangs instead of receiving 404 (#30100).
    const httpServer = createHttpServer(
      this.staticRoot ? createStaticWebClientHandler(this.staticRoot) : answerWithoutWebClient
    )
    // …
    httpServer.maxConnections = WEBSOCKET_TRANSPORT_MAX_TCP_CONNECTIONS
    httpServer.on('connection', (socket) => {
      if (
        this.sourceGuard?.admit(socket.remoteAddress) === false ||
        !this.sourceCap.admit(socket)
      ) {
        socket.destroy()
        return
      }
      // Disable Nagle so small interactive terminal/RPC frames don't stall on delayed ACKs.
      socket.setNoDelay(true)
    })

    const wss = new WebSocketServer({
      server: httpServer,
      maxPayload: WEBSOCKET_TRANSPORT_MAX_MESSAGE_BYTES
    })
```

**端口与绑定**（`src/main/runtime/rpc/server/runtime-rpc-pairing-types.ts`）：

```ts
export const DEFAULT_WS_PORT = 6768

// Unpaired desktop starts on loopback; explicit network pairing or serve may expose interfaces (STA-2370).
export const WS_BIND_HOST_LOOPBACK = '127.0.0.1'
export const WS_BIND_HOST_ALL_INTERFACES = '0.0.0.0'

// Bracket IPv6 or new URL cannot parse the advertised endpoint.
export function formatWsEndpoint(host: string, port: number): string {
  return `ws://${host.includes(':') ? `[${host}]` : host}:${port}`
}
```

启动时的绑定决策（`src/main/runtime/rpc/server/runtime-rpc-lifecycle.ts`）：

```ts
  // Default to loopback until explicit network pairing or a connected network-reach grant; local-only browser grants (STA-2370) and Relay-only phones (#36632) must never trigger reconnect exposure.
  protected resolveInitialWebSocketBindHost(): string {
    if (this.pinnedBindHost) {
      return this.pinnedBindHost
    }
    if (this.exposeNetworkByDefault) {
      return WS_BIND_HOST_ALL_INTERFACES
    }
    const hasConnectedNetworkDevice =
      this.deviceRegistry
        ?.listDevices()
        .some((device) => device.lastSeenAt > 0 && device.pairingReach === 'network') ?? false
    return hasConnectedNetworkDevice ? WS_BIND_HOST_ALL_INTERFACES : WS_BIND_HOST_LOOPBACK
  }
```

`--bind` 只接受字面 IP（`src/shared/remote-runtime/orcad-lifecycle/orcad-bind-address.ts`）：

```ts
// SSH forwarding needs only loopback; network exposure must be an explicit operator choice.
export const ORCAD_LOOPBACK_BIND_HOST = '127.0.0.1'
// …
/** Require literal IPs so DNS cannot silently choose a public/private bind interface. */
export function resolveOrcadBindHost(raw?: string): string {
  if (raw === undefined) {
    return ORCAD_LOOPBACK_BIND_HOST
  }
  // …
  if (isIP(value) === 0) {
    throw new OrcadBindAddressError(
      `--bind expects a literal IP address (got '${value}'). Hostnames are refused because ` +
        'DNS decides which interface would be bound. Use 127.0.0.1 for loopback, or ' +
        '0.0.0.0 to expose every interface.'
    )
  }
  return value
}
```

**orcad 命令行**（`src/main/orcad/serve-startup/orcad-command-arguments.ts` 的 `ORCAD_USAGE`，节选）：

```ts
export const ORCAD_USAGE = `orcad — the Orca runtime served without Electron.

Usage: orcad [options]

Options:
  --port <n>               WebSocket port, 0-65535; 0 picks a free port.
                           Defaults to ${DEFAULT_WS_PORT}, with a fallback if unavailable.
  --bind <ip>              Literal IP to bind (default ${ORCAD_LOOPBACK_BIND_HOST}, local only).
                           Use an SSH port-forward or a network IP for remote access.
  --pairing-address <addr> Address advertised in pairing offers when different
                           from the bind address (for example, a public hostname).
  --allow-public           Accept clients from public addresses. Without it only
                           localhost, LAN and Tailscale addresses connect, unless a
                           paired device has already connected from a public one.
  --refuse-public          Refuse public addresses even when older pairings, a
                           remembered public connection or --pairing-address
                           would accept them.
  --json                   Print the one-line server readiness JSON to stdout.
  --no-pairing             Do not create a client pairing offer at startup.
  --mobile-pairing         Create a mobile-scoped pairing offer with a QR code.
  --grant-desktop-control  Allow desktop control in the default runtime offer;
                           cannot combine with --no-pairing or --mobile-pairing.
  --recipe-json            Print only the VM recipe line; requires --project-root.
  --project-root <dir>     Existing absolute project directory for --recipe-json.
  --web-client-root <dir>  Serve the browser client from this directory (holds web-index.html).
  --version, -v            Print the server version and exit without starting the server.
  --help, -h               Print this text and exit without starting the server.
```

（其余：`--reclaim-stale-lock [--yes]`；环境变量 `ORCA_USER_DATA`、`NODE_USE_SYSTEM_CA`。模板里的 `${DEFAULT_WS_PORT}`=6768、`${ORCAD_LOOPBACK_BIND_HOST}`=127.0.0.1。`OrcadOptions` 见 `src/main/orcad/serve-startup/orcad-start-contract.ts`；`OrcadHandle = { readiness: ServeReadiness, managedStop, stop() }`。）

- 桌面 `orca serve`（Electron）用带 `--serve-` 前缀的同名 flag：`--serve-port`、`--serve-bind`、`--serve-pairing-address`、`--serve-allow-public`、`--serve-refuse-public`、`--serve-no-pairing`、`--serve-mobile-pairing`、`--serve-grant-desktop-control`、`--serve-recipe-json`、`--serve-project-root`，另有 `--pairing-code`、`--environment`（`src/shared/remote-runtime/serve-supervisor/serve-option-validation.ts`）。校验规则：`--mobile-pairing` 必须配非 loopback 的 `--bind`；`--grant-desktop-control` 只能用于默认 runtime offer；`--allow-public` 与 `--refuse-public` 互斥；`--recipe-json` 需要 `--project-root` 且必须有 runtime pairing。**`orca-ide serve` 这个命令名未验证**；能确认的是桌面应用名为 `orca-ide`（`desktopName: orca-ide.desktop`），且 macOS 打包版 `orca serve` 默认留在 Electron 里跑（`src/cli/runtime/serve/startup/serve-orcad-launch.ts`）。
- 端口回退：`wsFallbackPortLadder(DEFAULT_WS_PORT)`（`transports/websocket/ws-fallback-port-store.ts`）；managed orcad 首选端口 = ladder 最大值 + 1（`MANAGED_ORCAD_PREFERRED_WS_PORT`）；`requirePinnedPort` 时端口被占直接抛 `PinnedPortUnavailableError`；回退端口持久化，已配对端点因此仍可达。
- 就绪输出（**stdout 是就绪/配对 API**，诊断走 stderr，`src/main/server/serve-stdout-boundary.ts`）：

```ts
export type ServeReadiness = {
  runtimeId: string
  boundEndpoint: string | null
  advertisedEndpoint: string | null
  managedWslCliReconciliation: 'pending' | 'settled' | 'failed'
  pairing: ServePairingReadiness
  /** Optional for older/Electron hosts: absence means unreported, never healthy. Carries build identity, Node ABI and terminal-daemon self-test. */
  health?: OrcadHealth
}
// …
  if (output.mode === 'json') {
    return JSON.stringify({
      type: 'orca_server_ready',
      schemaVersion: 1,
      runtimeId: readiness.runtimeId,
      endpoint: readiness.boundEndpoint,
      boundEndpoint: readiness.boundEndpoint,
      advertisedEndpoint: readiness.advertisedEndpoint,
      managedWslCliReconciliation: readiness.managedWslCliReconciliation,
      pairing: readiness.pairing,
      ...(readiness.health ? { health: readiness.health } : {})
    })
  }
```

（`src/main/server/serve-readiness.ts`；`--recipe-json` 模式输出 `{ schemaVersion:1, pairingCode: pairing.url, projectRoot }`；人类可读模式打印 `Orca server ready` / Bound endpoint / Advertised endpoint / Build / Terminal daemon / Web client URL / Mobile pairing QR / Pairing URL。`ServePairingReadiness` 为 `{ available:true, url, endpoint, deviceId, webClientUrl, scope:'runtime'|'mobile', qr }` 或 `{ available:false, reason, guidance }`。）

**源地址准入**（`transports/websocket/source-admission/network-source-class.ts`）：`NETWORK_SOURCE_CLASSES = ['loopback','private','tailnet','public']`；tailnet = `100.64.0.0/10` + `fd7a:115c:a1e0::/48`；private = `10/8`、`172.16/12`、`192.168/16`、`169.254/16`、`fc00::/7`、`fe80::/10`。`orca serve` 的策略（`src/main/runtime/rpc/server/serve-network-source-policy.ts`）：

```ts
export type ServeNetworkSourcePolicy =
  | { kind: 'local-only'; forced?: true }
  | { kind: 'public-allowed'; reason: 'flag' | 'paired-public' | 'pairing-address' }
  | { kind: 'grandfathered'; devices: number }

export function resolveServeNetworkSourcePolicy(args: {
  options: ServeNetworkSourceOptions
  record: NetworkSourcePolicyRecord & { guardSince: number }
  devices: readonly DeviceEntry[]
}): ServeNetworkSourcePolicy {
  if (args.options.allowPublic) {
    return { kind: 'public-allowed', reason: 'flag' }
  }
  if (args.options.refusePublic) {
    return { kind: 'local-only', forced: true }
  }
  if (args.record.allowPublicSources) {
    return { kind: 'public-allowed', reason: 'paired-public' }
  }
  if (advertisesNonLocalAddress(args.options.pairingAddress)) {
    return { kind: 'public-allowed', reason: 'pairing-address' }
  }
  // Any row from before the guard (pending offers included) may belong to a client that reaches us from a public address.
  const predating = args.devices.filter(
    (device) => device.ephemeral !== true && device.pairedAt <= args.record.guardSince
  ).length
  return predating > 0 ? { kind: 'grandfathered', devices: predating } : { kind: 'local-only' }
}
```

（loopback 绑定时 guard 为 null；local-only 时用 `PublicSourceRefusal` 在 TCP accept 阶段拒绝；另有 `UnauthenticatedSourceCap` 限制未认证源的连接数。`--pairing-address` 的规范化见 `pairing/network/pairing-endpoint.ts` 与 `src/shared/network/pairing-url.ts`：只接受 hostname / host:port / IP 字面量 / `ws(s)://`，HTTP(S) 归一成 WS，拒绝 wildcard、`0` 端口、userinfo、path/query/hash。）

### 2.3 消息结构

`src/main/runtime/rpc/core.ts`（原文）：

```ts
export type RpcEnvelopeMeta = {
  runtimeId: string
}

export type RpcSuccess = {
  id: string
  ok: true
  result: unknown
  streaming?: true
  _meta: RpcEnvelopeMeta
}

export type RpcFailure = {
  id: string
  ok: false
  error: {
    code: string
    message: string
    data?: unknown
  }
  _meta: RpcEnvelopeMeta
}

export type RpcResponse = RpcSuccess | RpcFailure
```

```ts
export type RpcRequest = {
  id: string
  authToken: string
  method: string
  params?: unknown
  orchestrationContractVersion?: number
  orchestrationRequestId?: string
  // Untrusted wire input; only a paired Orca's runtime pairing admits it (orchestration-peer-caller).
  orchestrationPeerRun?: unknown
  compatibilityInvocationId?: string
  orchestrationCompatibilityEvidence?: OrchestrationCompatibilityEvidence
  // Untrusted wire evidence; runtime-source-admission validates it.
  expectedRuntimeSource?: unknown
  // Phone-supplied runtime target; validate at its point of use.
  executionHost?: unknown
  // Untrusted: the binary channel this stream's frames ride (runtime-binary-channel.ts).
  binaryChannel?: unknown
  binaryChannelCapabilities?: unknown
  stream?: boolean
}
```

- 方法声明：`defineMethod` / `defineStreamingMethod`，每个方法**必须**声明 `permission: RpcMethodPermission` 和 `share: RpcMethodShare`，参数是 zod schema；`requires` 声明 orcad 启动阶段依赖。`buildRegistry` 拒绝重名，并强制 `orchestration.*` 方法必须带 access check（否则抛 `orchestration_method_without_access`）。
- 分发：`RpcDispatcher`（`src/main/runtime/rpc/dispatcher.ts`）；本机 Unix 路径 `src/main/runtime/rpc/server/runtime-rpc-request-admission.ts`（`handleMessage` / `handleStreamingMessage` / `dispatchUnixMessage`）；WebSocket 路径 `src/main/runtime/rpc/server/runtime-rpc-websocket-dispatch.ts`（`handleWebSocketMessage`）。
- **事件流**：流式方法 `stream: true`，`dispatcher.dispatchStreaming(request, reply, …)` 多次回调 `reply`；WS 的 `reply(response, method?)` 附带方法名供客户端分流；订阅/退订（`terminal.subscribe` / `terminal.unsubscribe`、`session.tabs.unsubscribe`）有 `isRegistrationFencedUnsubscribe` 保护；清理按 `connectionId` / `clientId` 作用域（`runtime.cleanupSubscriptionsForConnection(connectionId)`，见 `runtime-rpc-lifecycle.ts` 的 `onClose`）。
- **二进制通道**：`binaryChannel` / `binaryChannelCapabilities` + `registerBinaryStreamHandler(streamId, handler)` / `registerBinaryMessageHandler`；终端流帧 `TerminalStreamFrame`（`src/shared/terminal/stream/terminal-stream-protocol.ts`，`readTerminalStreamFrameId` 判断是否可压缩）；服务端实现 `src/main/runtime/rpc/server/runtime-binary-channels.ts`、`runtime-rpc-binary-routing.ts`。
- **长轮询**（`src/main/runtime/rpc/server/runtime-rpc-long-poll.ts`）：把阻塞型调用分类为 `ask` / `browser-host` / `wait` / `agent-wait`，配额 16 + 16，超限返回 `runtime_busy`；Unix 侧 10s keepalive，WS 侧 15s 心跳。

```ts
export const KEEPALIVE_INTERVAL_MS = 10_000

// Reserve half the 32 connections for short RPCs; overflow returns runtime_busy.
export const LONG_POLL_CAP = 16
// Agent waits keep their own bounded pool so waiting on chats cannot starve terminal/ask/browser-host polls.
export const AGENT_WAIT_LONG_POLL_CAP = 16
// …
// Ask shares abort/keepalive wiring with a sub-cap; agent-wait has its own pool and skips local keepalives.
export type RuntimeLongPollClass = 'ask' | 'browser-host' | 'wait' | 'agent-wait'
```

被归类的方法：`worktree.rm`（带 `destroyHost`）→ wait；`orchestration.workerStart` → wait（「Worker readiness plus prompt verification can take 90–110s」）；`agent.launch` / `agent.launchReplay`（带 prompt 或 `target.kind === 'create-worktree'`）→ wait；`orchestration.dispatch`（`inject: true` 且 `to` 以 `ORCA_SESSION_ADDRESS_PREFIX` 开头）→ wait；`browser.clientHost.attach` → browser-host；`terminal.wait` → wait；`agent.wait` → agent-wait；`terminal.send`（`agentPrompt: true`）→ wait；`orchestration.ask` → ask（「Ask blocks by default up to 600s」）；`orchestration.check`（`wait: true`）→ wait。

- **超大响应分片**（`src/main/runtime/rpc/server/runtime-rpc-staged-replies.ts`）：超过单帧的响应暂存在服务端，客户端用 `rpc.readStagedReply` 分片读回；`rpc.callInParts` 包装请求；错误码 `reply_staged` / `reply_in_parts`；需要客户端能力 `RUNTIME_RPC_STAGED_REPLY_CLIENT_CAPABILITY`。

```ts
const MAX_STAGED_BYTES = 2 * RUNTIME_RPC_MAX_STAGED_REPLY_BYTES
// A client reads parts back to back; an abandoned reply is dropped after this idle time.
const STAGED_REPLY_IDLE_MS = 60_000

// A page reads one list at a time; a few concurrent readers fit, and a caller that never reads can't pile replies up.
const MAX_CALLER_READ_REPLIES_PER_DEVICE = 4
// …
  /** Frees what a closed socket's caller was reading: it restarts the request on its next socket. */
  dropSocket(socket: CallerSocket): void {
    for (const [replyId, reply] of this.replies) {
      if (reply.callerSocket === socket) {
        this.drop(replyId)
      }
    }
  }
```

- **协议版本与能力协商**（`src/shared/remote-runtime/protocol/protocol-version.ts`）：

```ts
// Runtime protocol ranges permit app-version drift across desktop/server/CLI/mobile. Bump for removed methods/required params,
// changed field meaning (units/nullability), framing or auth; optional fields, new methods and ignorable events are additive.
// Raise minimum client/server versions to refuse unsupported peers; never require equal app versions.

export const RUNTIME_PROTOCOL_VERSION = 3
export const MIN_COMPATIBLE_RUNTIME_CLIENT_VERSION = 2
export const MIN_COMPATIBLE_RUNTIME_SERVER_VERSION = 2
```

能力是字符串常量集合 `RUNTIME_CAPABILITIES`（聚合自各域模块：`DEVICE_KEY_*`、`E2EE_V2_AES256GCM_RUNTIME_CAPABILITY`、`E2EE_V2_TOKEN_CAPABILITIES_RUNTIME_CAPABILITY`、`PAIRING_TICKET_EXCHANGE_*`、`PAIRING_OFFER_CREATOR_*`、MOBILE、ORCAD、ORCHESTRATION、agent-launch、AGENT_SESSION、ACCOUNT、SKILL、AUTOMATION、WORKTREE、TERMINAL、FILES、BROWSER、SOURCE_CONTROL、TASK_SOURCE、AI_VAULT、BOT、MCP_SERVERS 等）；socket 认证后通过 `runtime.clientCapabilities.update` 更新（`capabilitySource`）。

### 2.4 断线重连与补发

**没有「事件序号 + 重放/补发」的实现**：`src/main/runtime/events/` 只有 3 个文件——`event-listener-fanout.ts`（每个 emitter/event 共享一个原生 listener，避免 Node 10-listener 警告）、`revisioned-state.ts`（`RevisionedState<S>`：值 + 单调 `revision`，`createRevisionClock()` 让多个状态共用一个时钟）、`runtime-listener-delivery.ts`。事件模型是「推送 + revision」，客户端据此重读状态。已确认的相关机制：

1. 终端会话由 detached daemon 持有（scrollback、screen state），客户端重连后重新订阅即可拿到当前状态——`docs/ARCHITECTURE.md`：「Terminal sessions, scrollback and screen state. It is detached, so terminals survive an app restart.」
2. staged reply 不跨连接保留：socket 关闭即 `dropSocket`（注释：「it restarts the request on its next socket」）。
3. WS 心跳 15s（`RemoteRuntimeServerHeartbeat`）、pre-auth 10s、连接上限 128 / TCP 256；半开连接靠「15s 探测 + 连续丢失」在约 60s 内判定。
4. 断开时的服务端清理（`runtime-rpc-lifecycle.ts` 的 `onClose`）：`dispatchAborts.abortAll(ws)`、`stagedReplies.dropSocket(ws)`、`mobileDesktopRelay.closePhoneConnection(connectionId)`、`binaryChannels.closeSocket(connectionId)`、`runtime.cleanupSubscriptionsForConnection(connectionId)`、`stagedFileSaves.abortConnection(connectionId)`、`binaryMessageRouter.deleteConnection`、`forgetPeerViewPicks`；同一设备还有其他连接时不触发 `onClientDisconnected`。
5. 长轮询在连接断开时通过 `AbortSignal` 释放等待者（`runtime-rpc-request-admission.ts` 把 `context.signal` 传给 `dispatcher.dispatch`；`stopsOnDisconnect` 决定哪些方法随断连取消）。
6. 设备级断连记账：`runtime-rpc-client-connection-log.ts`（connected / disconnected）、`device-registry-sightings.ts`、`updateLastSeenDeferred`。
7. daemon socket 端点所有权协议（`src/main/daemon/AGENTS.md`）：私有 `.p<hex>` 名 bind → 独占 `link` → `EEXIST` 时连接证明 incumbent 已死 → 复查 → 再探一次 → 单次 `rename` 替换 → 校验；「Never collapse "can't tell" into "dead"」「A signal-live PID is not a live daemon」「Do not add a sweeper」「Never remove the endpoint on shutdown」。

### 2.5 认证、配对（access link）、令牌、TLS 假设

**结论：明文 `ws://` + 应用层 E2EE + 每设备 token；不使用 TLS。** 三处源码注释互相印证：

- `runtime-rpc-lifecycle.ts`：「Per-device tokens/E2EE avoid React Native's inability to pin self-signed TLS certificates.」
- `e2ee-keypair.ts`：「QR public keys let paired clients derive application-layer ECDH encryption over plain WebSockets.」
- `ws-transport.ts`：「auth is per-device tokens, and E2EE runs above this layer.」

（`formatWsEndpoint` 只产出 `ws://`；`createWebClientUrl` 会把 `wss:` 映射成 `https:`，说明代码路径上兼容 `wss`，但服务端 transport 不创建 TLS。TLS 假设：**由 SSH 隧道 / Tailscale / Relay（wss）承担**，见 2.6 与 3.1。）

**主机 E2EE 身份**（`src/main/runtime/rpc/server/pairing/e2ee-keypair.ts`）：

```ts
// QR public keys let paired clients derive application-layer ECDH encryption over plain WebSockets.
import { existsSync, readFileSync, statSync } from 'node:fs'
import { join } from 'node:path'
import nacl from 'tweetnacl'
// …
export function writeNewE2EEKeypair(
  userDataPath: string,
  write: (path: string, value: unknown) => boolean = (path, value) =>
    writeSecureJsonFile(path, value, { durable: 'compatible' })
): E2EEKeypair {
  const keypair = nacl.box.keyPair()
  const publicKeyB64 = Buffer.from(keypair.publicKey).toString('base64')
  const secretKeyB64 = Buffer.from(keypair.secretKey).toString('base64')

  const data: KeypairFile = { v: KEYPAIR_VERSION, publicKeyB64, secretKeyB64 }
  write(join(userDataPath, KEYPAIR_FILENAME), data)

  return { publicKey: keypair.publicKey, secretKey: keypair.secretKey, publicKeyB64 }
}
```

（读不到 keypair 文件时**拒绝重新生成**——「Refusing to regenerate it, which would invalidate every paired device.」）

**配对 offer（access link）**：`MobilePairingOfferAvailable { pairingUrl, endpoint, deviceId, webClientUrl, offerExpiresAt（null = 直到被扫描）, connectionMode }`；不可用时 `{ available:false, reason, guidance, relayFailure? }`（`runtime-rpc-pairing-types.ts`）。不可用原因 `PairingOfferUnavailableReason = 'websocket_unavailable' | 'device_registry_unavailable' | 'revoked' | 'e2ee_key_unavailable' | 'invalid_advertised_endpoint' | 'relay_mint_failed' | 'network_exposure_failed'`（`src/shared/remote-runtime/orcad-distribution/orcad-health-types.ts`）。二维码由 `qrcode` 渲染到终端（`src/main/server/serve-pairing-output.ts`）。scope 为 `runtime` 或 `mobile`；`--mobile-pairing` 必须配非 loopback 的 `--bind`。相关文件：`pairing/mobile-pairing-offer-mint.ts`、`mobile-pairing-qr.ts`、`pairing-offer-expiry.ts`、`pairing-offer-requests.ts`、`pairing-offer-prerequisites.ts`、`network/pairing-endpoint.ts`、`network/pairing-direct-endpoints.ts`、`network/pairing-network-interfaces.ts`、`windows-firewall-remote-scope.ts`。

**pairing URL 的内容**（`src/main/runtime/rpc/server/runtime-rpc-pairing.ts` 的 `createPairingOffer`，原文）：链接里带端点、一次性 pairing token、主机 E2EE 公钥、设备 id、scope（runtime 还要带 hostDescriptor），由 `encodePairingOffer`（`src/shared/remote-runtime/pairing/pairing.ts`）编码，`PAIRING_OFFER_VERSION` 来自 `.../pairing/mobile-relay-pairing-offer.ts`。

```ts
    const pairingUrl = encodePairingOffer({
      v: PAIRING_OFFER_VERSION,
      endpoint,
      deviceToken: device.token,
      publicKeyB64,
      pairedDeviceId: device.deviceId,
      scope,
      ...(this.hostDescriptor && scope === 'runtime' ? { hostDescriptor: this.hostDescriptor } : {})
    })
    return {
      available: true,
      pairingUrl,
      endpoint,
      deviceId: device.deviceId,
      webClientUrl:
        this.webClientRoot && scope === 'runtime' ? createWebClientUrl(endpoint, pairingUrl) : null,
      offerExpiresAt: device.offerExpiresAt ?? null
    }
```

（`createPairingOffer(args)` 参数：`address?`、`name?`（默认 `CLI <日期>`）、`rotate?`、`scope?`（默认 `runtime`）、`reach?`（默认 `network`）、`grants?`（「Grant administrative permissions only at pairing, never as later device upgrades」）、`offerTtlMs?`（仅桌面 UI；headless offer 一直有效直到被扫描）、`createdByDeviceId?`、`deviceId?`、`accountPhone?`。前置条件 `validatePairingOfferPrerequisites`：pairing 初始化、WS 端点、device registry、E2EE 公钥。手机连接模式 `MobilePairingConnectionMode = 'automatic' | 'local-only'`：未登录桌面默认 LAN，Relay 需要显式选择（`src/shared/remote-runtime/pairing/mobile-pairing-connection-mode.ts`）。）

**设备行 `DeviceEntry`**（`pairing/device-entry.ts`，字段全集）：`deviceId`、`name`、`token?`（旧明文，不再写盘）、`tokenHash?`、`scope: DeviceScope`、`pairedAt`、`lastSeenAt`、`lastSourceClass?`、`relayBinding?`、`mobilePairingConnectionMode?`、`pairingReach?`（`this-computer` / `network`…）、「STA-2370: local-only grants prove no off-host reach for listener binding」）、`pushRegistration?`、`hasRegisteredOwnPush?`、`parentDeviceId?`（「Relayed phones lose access with their parent desktop grant」）、`orcaAccount?`、`phoneKey?`、`grants?: RuntimeDeviceGrant[]`、`credentialRevision?`、`callerFingerprint?`、`credentialKind?: 'device-key'`、`devicePublicKeyB64?`、`forkedFrom?`、`bearerRetired?`、`ephemeral?`（session-only 浏览器 key）、`delegatedBrowser?`、`offerExpiresAt?`、`legacyE2EEAuthAt?`、`ticket?`、`exchangeToken?`、`exchangeTokenHash?`、`ticketFirstSeenAt?`、`servesSessionBrowsers?`、`createdByDeviceId?`、`originClientInstanceId?`、`accountPhone?`。判定函数：`isPairedRemoteClientDevice`（`lastSeenAt > 0 && pairingReach !== 'this-computer'`）、`isPendingTokenRow`（`lastSeenAt === 0` 且有 token 且非 keyed）、`isExpiredPairingOffer`、`isStillAuthenticated`（`credentialRevision` 必须一致 + token matcher）、`withPairedParent`（「Forks and delegated phones lose authority with any ancestor pairing」）、`findTokenDevice`、`findPrincipalDevice`、`lookupDeviceKeyRow`。

**Web 客户端 URL**：pairing 放在 **URL fragment** 里（`runtime-rpc-pairing-types.ts`）：

```ts
export function createWebClientUrl(endpoint: string, pairingUrl: string): string {
  const url = new URL(endpoint)
  url.protocol = url.protocol === 'wss:' ? 'https:' : 'http:'
  url.pathname = webClientPathForEndpoint(url.pathname)
  url.search = ''
  // Credential-bearing pairing fragments stay out of proxy logs and Referer headers.
  url.hash = `pairing=${encodeURIComponent(pairingUrl)}`
  return url.toString()
}
```

**设备令牌**（`pairing/device-token-hash.ts`）：SHA-256 hex，`timingSafeEqual` 比较，长度上限 512（host-minted 48 hex，client exchange 48–128 hex），落盘只存 hash：

```ts
export function hashPairingToken(token: string): string {
  return createHash('sha256').update(token).digest('hex')
}
// …
function constantTimeEqualBuffer(stored: string, candidateBuf: Buffer): boolean {
  const storedBuf = Buffer.from(stored, 'utf8')
  return storedBuf.length === candidateBuf.length && timingSafeEqual(storedBuf, candidateBuf)
}
// …
/** Ensures no bearer token or exchange token is persisted in plaintext to orca-devices.json. */
export function stripPlaintextTokensForDisk(device: DeviceEntry): DeviceEntry {
  if (device.token === undefined && device.exchangeToken === undefined) {
    return device
  }
  const { token, exchangeToken, ...rest } = device
  const tokenHash = device.tokenHash ?? (token !== undefined ? hashPairingToken(token) : undefined)
  const exchangeTokenHash =
    device.exchangeTokenHash ??
    (exchangeToken !== undefined ? hashPairingToken(exchangeToken) : undefined)
  return {
    ...rest,
    ...(tokenHash !== undefined ? { tokenHash } : {}),
    ...(exchangeTokenHash !== undefined ? { exchangeTokenHash } : {})
  }
}
```

**单次配对票据**（`pairing/pairing-ticket-exchange.ts`）：

```ts
/**
 * Single-use pairing tickets. A client signed in with the pairing token proposes its own
 * replacement; the pairing token keeps working until the client first signs in with the
 * replacement, so a lost reply never strands it. That sign-in retires the pairing token.
 */
// Clients exchange right after their first sign-in. A code that has worked as a plain token for
// longer may already be in use by several older clients, so it is never retired after that.
export const TICKET_EXCHANGE_WINDOW_MS = 10 * 60_000
```

错误码：`device_not_found` / `not_a_ticket` / `delegated_device` / `ticket_already_exchanged` / `device_token_in_use` / `ticket_window_closed` / `ticket_exchange_pending`。换成新 token 后 `credentialRevision + 1`（「Sockets still on the pairing token fail their next request」）。浏览器 device-key fork（`credentialKind: 'device-key'`、`forkedFrom`、`ephemeral`）走 `planForkedTicketRetirement`（`bearerRetired: true`）。RPC 侧：`pairing.exchangeTicket`（`DeviceSelfRpcContext.exchangePairingTicket`，契约 `src/shared/remote-runtime/pairing/ticket-exchange-contract.ts`）、`pairing.registerDeviceKey`（`device-key-registration-contract.ts`）。

**每请求鉴权（WebSocket）**，`runtime-rpc-websocket-dispatch.ts`：

```ts
    const requestToken =
      typeof (request as Record<string, unknown>).deviceToken === 'string'
        ? ((request as Record<string, unknown>).deviceToken as string)
        : null
    // Why: a keyed socket proved no token, so any request token is a mismatch.
    const boundToken = authenticatedSocket
      ? (authenticatedSocket.device.deviceToken ?? null)
      : authenticatedDeviceToken
    if (requestToken && (authenticatedSocket || boundToken) && requestToken !== boundToken) {
      reply(JSON.stringify(this.buildError(request.id, 'unauthorized', 'Device token mismatch')))
      return
    }
    // …
    const token = boundToken ?? requestToken
    if (!token && !authenticatedSocket) {
      reply(JSON.stringify(this.buildError(request.id, 'unauthorized', 'Missing device token')))
      return
    }
    // Recheck device/credential revision per request so revocation refuses immediately, before socket close.
    const device = authenticatedSocket
      ? this.deviceRegistry?.resolveAuthenticatedPrincipal(authenticatedSocket.device)
      : this.deviceRegistry?.validateToken(token ?? '')
    if (!device) {
      reply(JSON.stringify(this.buildError(request.id, 'unauthorized', 'Invalid device token')))
      return
    }
```

（之后：`accountPhones.refuses(...)` → `phone_pass_required`；`devicePrincipalOf`；teammate 视图路由 `routeOwnerDeviceViewRequest` → `forbidden: unknown_tab_list_person`；`callerScopeOf(device, direct && hasUpgradeOrigin)`；撤销设备时 `terminateClientConnections` 直接 terminate，不走 close 握手。）

**每请求鉴权（本地 Unix socket）**，`runtime-rpc-request-admission.ts`：

```ts
  protected parseAndAuth(
    rawMessage: string
  ): { request: RpcRequest; callerScope: RpcCallerScope } | { error: RpcResponse } {
    let request: RpcRequest
    try {
      request = JSON.parse(rawMessage) as RpcRequest
    } catch {
      return { error: this.buildError('unknown', 'bad_request', 'Invalid JSON request') }
    }

    if (typeof request.id !== 'string' || request.id.length === 0) {
      return { error: this.buildError('unknown', 'bad_request', 'Missing request id') }
    }
    if (typeof request.method !== 'string' || request.method.length === 0) {
      return { error: this.buildError(request.id, 'bad_request', 'Missing RPC method') }
    }
    if (typeof request.authToken !== 'string' || request.authToken.length === 0) {
      return { error: this.buildError(request.id, 'unauthorized', 'Missing auth token') }
    }
    if (request.authToken === this.authToken) {
      return { request, callerScope: OWNER_RPC_CALLER_SCOPE }
    }
    return { error: this.buildError(request.id, 'unauthorized', 'Invalid auth token') }
  }
```

（共享 token 来自 mode-0600 的 `orca-runtime.json`；`writeMetadata()` 写 `{ runtimeId, pid, transports, authToken, startedAt }`；`watchMetadataOwnership()` 在 runtime 死掉后重新发布 metadata。）

**E2EE 通道建立**（`src/main/runtime/rpc/mobile/mobile-socket-wiring.ts`）：

```ts
    const connectionId = randomBytes(8).toString('hex')
    this.connectionIds.set(ws, connectionId)
    const channel = new E2EEChannel(ws, {
      serverSecretKey: this.options.e2eeKeypair.secretKey,
      transportContext:
        metadata.transport === 'relay'
          ? { transport: 'relay', relayHostId: metadata.relayHostId }
          : { transport: 'direct' },
      requireV2: metadata.transport === 'relay',
      outboundMemoryBudget:
        metadata.transport === 'relay' && metadata.carrier
          ? this.laneMemoryBudget
          : this.outboundMemoryBudget,
      initialV2Session,
      ...createMobileDeviceAuthResolvers(this.deviceStores, metadata),
      onReady: (readyChannel, device) => { /* … 记录 transcriptHashB64 / capabilitySource … */ },
      onError: (code, reason) => {
        const reportUnpairedDevice = code === 4001 && reason === 'Unauthorized'
        // …
```

（`E2EEChannel` 在 `rpc/mobile/e2ee/e2ee-channel.ts`，v2 会话 `e2ee/mobile-e2ee-v2-desktop-session.ts`，relay 提前握手 `mobile-e2ee-early-session.ts`，出站内存预算 `e2ee/mobile-e2ee-outbound-memory-budget.ts`；认证失败 close code `4001 'Unauthorized'`，direct 失败才提示本地重新配对，relay 由上游鉴权；`transcriptHashB64` 区分 v2 / legacy。）

**权限与范围**（`src/main/runtime/rpc/callers/rpc-caller-scope.ts`）：

```ts
export type RpcCallerScope =
  | { kind: 'owner' }
  /** Delegated phones inherit at most their paired desktop's scope, which never includes pairing-admin. */
  | { kind: 'mobile'; delegated?: boolean }
  | {
      kind: 'runtime-paired'
      grants: readonly RuntimeDeviceGrant[]
      browser?: true
      /** Test-only: a desktop paired over Relay keeps its own Relay credential, as a phone does. */
      relayCredentialSelf?: true
    }
  /** A teammate the owner shared one bot with, by the share row their device key signed in as. */
  | BotShareCallerScope

// …
// Remote UI needs settings/accounts/skills/SSH/updates; workspace already runs host-user commands (rpc-method-permission.ts).
// Desktop control requires pairing-time grant; pairing admin is never granted.
const RUNTIME_PAIRED_STANDARD: ReadonlySet<RpcMethodPermission> = new Set([
  'workspace',
  'settings-write',
  'accounts-admin',
  'skills-admin',
  'host-admin',
  'device-self'
])
```

- `denyRpcMethodForCaller(scope, methodName, permission, share)`：mobile 必须在 `MOBILE_RPC_METHOD_ALLOWLIST` 内，delegated phone 不能用 `pairing-admin`；bot-share 按 `teammateMethodClass(methodName) !== 'refused'`（workspace tier）或 `share !== 'not-shared'`（chats-only），`chatOnly` 再限 `PHONE_CHAT_METHODS`；owner 或未声明 permission 一律放行；runtime-paired 需要 permission 在标准集或 `scope.grants` 内；`relayCredentialSelf` 额外放行 `pairing.getEndpoints` / `pairing.provisionRelay`。
- 手机只能调 `MOBILE_RPC_METHOD_ROUTES`（`runtime-rpc-mobile-method-routing.ts`）里登记的方法（`ARCHITECTURE.md`：「Methods without one are refused」）。
- teammate 可调方法清单：`src/main/runtime/rpc/callers/teammate-method-classes.json`，测试 `src/main/bots/team-share/teammate-rules.test.ts`。
- `executionHost` 字段决定 relay 到哪个执行主机（`parseExecutionHostId`：local / ssh / runtime）；「Relay only to configured execution hosts; unreachable targets fail, never run locally.」错误码 `remote_runtime_unavailable`（「Servers are reachable only over an encrypted pairing」）。
- 方法权限枚举（`src/main/runtime/rpc/callers/rpc-method-permission.ts`，原文）：

```ts
export type RpcMethodPermission =
  /** Projects, worktrees, terminals, files, git, browser, orchestration and integrations; equals
   *  running commands as this host's user. */
  | 'workspace'
  /** Drives this machine's own desktop: clicks, keys and app state outside Orca. */
  | 'desktop-control'
  /** Adds, removes or switches agent and integration accounts and their credentials. */
  | 'accounts-admin'
  /** Changes Orca settings. */
  | 'settings-write'
  /** Installs, publishes or removes agent skills. */
  | 'skills-admin'
  /** Pairing offers, relay credentials and push registration for paired devices. */
  | 'pairing-admin'
  /** Updates, managed servers, SSH connections, plugins and network tunnels on this host. */
  | 'host-admin'
  /** Changes only the caller's own paired-device credential (never another device's). */
  | 'device-self'

/** Administrative permissions a paired runtime client holds only when granted at pairing time. */
export const RUNTIME_DEVICE_GRANTS = [
  'desktop-control'
] as const satisfies readonly RpcMethodPermission[]
```

（文件头注释：「Declare permissions for every method; rpc-caller-scope.ts grants them per caller. … Paired runtime clients need a pairing-time desktop-control grant and never receive pairing-admin.」）

### 2.6 Relay 与云端（`cloud/README.md` 原文要点）

- 「Phones and desktops never talk to each other directly: each opens an outbound WebSocket to a relay cell, the relay pairs the two sessions, and it splices frames between them. A director assigns hosts to cells and coordinates migrations; cells carry the user connections.」
- `packages/relay-contract`：relay、桌面端、移动端共享的 wire contract（frame shapes、close codes、admission budgets、splice state machine）。`apps/relay`：同一镜像按 `ORCA_RELAY_ROLE`（director / cell / combined）运行。`apps/relay-fence-broker`、`apps/push` + `packages/push-contract`（APNs/FCM；桌面主机用同一把 X25519 key 应答加密挑战换取 24 小时 session，再注册手机的 push token）、`packages/connector-contract`（Slack/Linear/GitHub 事件）。
- 环境变量：`ORCA_RELAY_PUBLIC_URL`、`ORCA_RELAY_CELL_URL`、`ORCA_RELAY_AUTH_ISSUER`、`ORCA_RELAY_JWKS_URL`、`ORCA_RELAY_ADMIN_AUDIENCE`、`ORCA_RELAY_DEPLOY_SERVICE_ACCOUNT`、`ORCA_RELAY_ASSIGNMENT_SIGNING_KEY`、`ORCA_RELAY_CELLS_JSON`；生产 PostgreSQL，测试/本地 SQLite。
- 部署配置在私有仓库 `stablyai/orca-cloud`；本仓库只含公开的 relay runtime 与 wire contract（MIT）。安全评审记录：`cloud/docs/relay-security-2026-10-21.md`。
- 客户端侧：`src/main/runtime/rpc/transports/relay-transport.ts`、`relay-data-socket-opener.ts`、`relay-websocket-origin.ts`；服务端侧 `runtime-client-relay-admission.ts`、`runtime-client-relay-dispatch.ts`、`runtime-one-link-relay-*.ts`；`src/main/runtime/mobile-cloud-relay/`、`mobile-desktop-relay/`。

### 2.7 对 sujinn 的直接含义

可直接照搬的形状：单 RPC 契约（schema + 方法注册表 + permission/share 声明）、Unix socket NDJSON + WebSocket 双传输、stdout 单行就绪 JSON、E2EE + device token 取代 TLS、pairing 放 URL fragment、staged reply 分片、long-poll 分类与配额、源地址分类与 public 拒绝、协议版本 + capability 协商、`executionHost` 路由、daemon socket 所有权协议。

## 3. 远程模式

### 3.1 三种「远程」：SSH target、Remote Orca Server、per-workspace 云 VM

README「Run Anywhere」原文：「Pair a Remote Orca Server, work on any SSH host, or give a worktree its own cloud VM. Your agents keep running when your laptop sleeps.」

执行主机模型（`src/shared/execution-host/execution-host.ts`）：

```ts
export const LOCAL_EXECUTION_HOST_ID = 'local'
export const ALL_EXECUTION_HOSTS_SCOPE = 'all'

export type ExecutionHostKind = 'local' | 'ssh' | 'runtime'
export type ExecutionHostId = typeof LOCAL_EXECUTION_HOST_ID | `ssh:${string}` | `runtime:${string}`
// …
export type ParsedExecutionHost =
  | { kind: 'local'; id: typeof LOCAL_EXECUTION_HOST_ID }
  | { kind: 'ssh'; id: `ssh:${string}`; targetId: string }
  | { kind: 'runtime'; id: `runtime:${string}`; environmentId: string }
// …
// Only recipe VMs use runtime-ssh-: each provision replaces their address/filesystem. Main hides targets by owner.
export const RUNTIME_OWNED_SSH_TARGET_ID_PREFIX = 'runtime-ssh-'
/** Machine-provider targets: owned like recipe VMs, but persistent, so not `runtime-ssh-`. */
export const MACHINE_SSH_TARGET_ID_PREFIX = 'machine-'
```

- `ssh:<encodeURIComponent(targetId)>` = 客户端直接拨号 SSH 目标（文件走 SFTP、PTY/Git 走 SSH）；`runtime:<encodeURIComponent(environmentId)>` = 一个跑着 orcad 的 runtime environment（Remote Orca Server）。`runtime:` 行旁边的 legacy `repo.connectionId` 表示该环境内部的嵌套 SSH target（`getRepoSshConnectionId`：「Beside runtime:<env>, it names that environment's nested SSH target」）；客户端 PTY/Git 路由必须用 `getRepoDialableSshTargetId`（「nested targets require an environment too」）。
- recipe VM 的 SSH target 前缀 `runtime-ssh-`（每次 provision 换地址和文件系统）；machine-provider target 前缀 `machine-`；冲突哨兵 `UNRESOLVED_OWNER_HOST_ID = 'runtime:unresolved-owner'`（不可拨号）。
- worktree 归属：`getWorktreeExecutionHostId(worktree.hostId ?? repo host ?? default)`；`Worktree.runtimeOwnerEnvironmentId` 是「Renderer projection of the paired runtime that transports operations to `hostId`」；请求省略 scope = 本机（`requestedExecutionHostScope`）。

| | SSH target（`ssh:<id>`） | Remote Orca Server（`runtime:<env>`） |
| --- | --- | --- |
| 传输 | 客户端用 `ssh2` 直连（`src/main/ssh/`，补丁 `config/patches/ssh2@1.17.0.patch`）；文件 SFTP、终端/Git 走 SSH | 客户端用 WebSocket 连该环境的 orcad（`main -- "WebSocket, direct or over an SSH / wsl.exe tunnel" --> orcad`；CLI 选远程 server 时 `cli -- WebSocket --> orcad`） |
| 远端进程 | 无 orcad，只有 SSH + 远程 shell | orcad（完整 runtime + terminal daemon + PTY host） |
| 协议 | SSH / SFTP（如 `DshHookService.installRemote(sftp, remoteHome)`） | 与本地同一套 RPC（E2EE、device token、staged reply、capability 协商） |
| 路由 | `relayMobileRequest`：`kind === 'local' || 'ssh'` → 本地执行 | `kind === 'runtime'` → `mobileDesktopRelay.forward(...)` / `relayRuntimeClientCall`；不可达返回 `remote_runtime_unavailable`，「never run locally」 |
| 安装/更新 | 无 | `src/main/managed-server/`（orcad 安装/更新/连接）、`src/main/orcad/updates/`（远程 updater） |
| 其他 | `src/main/wsl/`（WSL 发行版）、`src/main/environment-providers/`、`src/main/ephemeral-vm/`（recipe VM）、`src/main/orcad/profile-state/serve-profile-ssh-targets.ts` | `src/main/runtime/hosts/`、`src/main/remote-policies/`、`src/main/remote-layout-snapshot/` |

（目录树与实现要点见 3.5–3.7。）

### 3.2 `orca serve` 如何选择 orcad / Electron

`src/cli/runtime/serve/startup/serve-orcad-launch.ts`（原文要点）：

- 「The app selects the local serve runtime; the CLI runs that selection.」
- `resolveLocalServeRuntime`：打包 macOS 且需要 update handoff 时保持 Electron——「packaged macOS serve stays on Electron so paired clients can still update it (orcad has no app updater)」，除非 `SERVE_RUNTIME_ENV === 'orcad'`（「e.g. over SSH with no desktop login, where Electron cannot start」）。
- Bun AOT 编译的 orcad 二进制自身就是 server runtime（`{ kind:'orcad', runtime: process.execPath, entry: '' }`）；否则以 `ELECTRON_RUN_AS_NODE=1 BUN_BE_BUN=1` 跑 `out/main/<ORCAD_LOCAL_SERVE_SELECTION_ENTRY>.js` 询问 app（`SELECTION_TIMEOUT_MS = 10 * 60_000`），解析 `ServeRuntimeSelection`，失败回退 Electron。
- `orcadServeProcessSpec`：env `ORCA_USER_DATA`（与桌面共用 profile，「its instance lock makes the two refuse each other」）、`ORCA_VERSION`、`ORCA_SERVE_SUPERVISED_ENV=1`（`--supervise`：「A service manager restarts this server, so it must not run terminals that die with it」）、supervisor IPC env（`ORCA_SERVE_SUPERVISOR_IPC_ENV` / `ORCA_SERVE_CANDIDATE_TXN_ENV`）；参数由 `orcadServeArgs(args, webClientRoot)` 生成；`--recipe-json` 时 detached + 管道读 recipe 行。
- 「Electron serve binds every interface (`exposeNetworkByDefault`); orcad does it on request.」
- profile 已被占用时 `refuseIfProfileServed`（退出码 3）；Linux x64 有 supervised orcad update controller（`serve-orcad-update-controller.js`）；监督 stdout 脱敏 `serve-pairing-redaction.ts`。

服务端组装（`src/main/orcad/host-runtime/orcad-entry.ts` → `startBackendCore`；`orcad-runtime-rpc.ts`）：

```ts
export function createOrcadRuntimeRpcServer(
  runtime: OrcaRuntimeService,
  userDataPath: string,
  options: OrcadOptions,
  bindHost: string,
  onRemoteRuntimeClientReady?: () => void
): OrcaRuntimeRpcServer {
  clearDesktopRuntimeFallbackPort(userDataPath)
  return new OrcaRuntimeRpcServer({
    runtime,
    userDataPath,
    enableWebSocket: true,
    fenceUntilCommitted: orcadCandidateUncommitted(),
    // Pin operator exposure across restarts; pairing must not silently widen a loopback bind.
    pinnedBindHost: bindHost,
    onRemoteRuntimeClientReady: onRemoteRuntimeClientReady && {
      notify: onRemoteRuntimeClientReady,
      includeForwardedPairings: Boolean(options.pairingAddress)
    },
    serveNetworkSources: {
      allowPublic: options.allowPublic === true,
      refusePublic: options.refusePublic === true,
      pairingAddress: options.pairingAddress ?? null
    },
    webClientRoot: resolveOrcadWebClientRoot(options.webClientRoot),
    ...orcadWsPortOptions(options.port)
  })
}
```

（`startOrcad`：`installOrcadHostAdapters()`、`trackManagedProviderRelayOwnership()`、`stampRuntimeSourceEnv(process.env, null)`、设 `ORCA_USER_DATA_PATH`，再 `startBackendCore({ userDataPath, supervised, options, prepareCliLauncher, prepareSecrets, runQuitHandlers })`——即 orcad 与桌面 backend 进程共用同一个 core runtime 启动链。）

### 3.3 会话如何在服务端保活

- **终端**：detached terminal daemon 持有会话、scrollback、screen state；`src/main/daemon/AGENTS.md` 记录端点所有权协议与踩坑清单（见 2.4 第 7 条）。
- **orcad 生命周期**：`instance-lock/`（数据根单实例锁、`--reclaim-stale-lock` 回收）、`host-lifecycle/managed-stop/`（`--orcad-complete-managed-stop` / `--orcad-cancel-managed-stop`）、`host-lifecycle/idle-exit/orcad-managed-idle-exit-host.ts`（managed idle exit；`MobileSocketWiring.idleBlockingConnectionCount` 决定哪些连接阻止 idle 退出）、`daemon/orcad-daemon-supervision.ts`、`daemon/orcad-daemon-retirement.ts`、`diagnostics/orcad-event-loop-watchdog.ts`、`diagnostics/orcad-health.ts`（`OrcadHealth`：buildVersion / buildHash / nodeVersion / nodeAbi + `terminalDaemon.state` / `selfTest` / `ownsFreshSessions` / `processCeiling`）。
- **被监督模式**：`ORCA_SERVE_SUPERVISED_ENV=1`（`serve-supervised-terminal-durability.ts`）：被服务管理器重启的 server 不跑「随它而死」的终端。
- **心跳与保活**：WS 15s 心跳（`RemoteRuntimeServerHeartbeat`）、pre-auth 10s；Unix 长轮询 keepalive 10s；长轮询配额 16+16。
- **更新**：`src/main/orcad/updates/`（release source / archive / stream、staging、team policy、terminal restart safety、standalone slot GC）、`build:orcad-template` / `build:orcad-prebuilds`、artifact slots 校验（`artifact-slots/orcad-artifact-source-verification.ts`、`orcad-artifact-materializer.ts`）。

### 3.4 多客户端如何共享同一运行时

- 设备/连接模型：`deviceId`（设备）+ `connectionId`（每 socket，WS 为 8 字节 hex、Unix 为 `unix-N`）+ `clientId`；`onClose` 只有在 `hasOtherConnections === false` 时才 `runtime.onClientDisconnected(deviceId)`。
- 同一 runtime 上的其他桌面：`peerDesktops`（`src/shared/remote-runtime/orcad-lifecycle/orcad-peer-desktops-contract.ts`：`list(callerClientInstanceId)` / `declare(clientInstanceId)`）。
- 手机经桌面 relay：`src/main/runtime/mobile-desktop-relay/`、`delegatedMobileDevices.sync(phones, clientInstanceId)`、`pairedDesktopMobileOffers`、`delegatedPhoneServerOffers`；`sharedHostOneLinkOn`（`src/main/bots/team-share/shared-host-one-link-switch.ts`）决定 teammate 的 link 能否承载其他 share（`RelayLinkLanes`）。
- teammate 共享：`bot-share` caller scope（workspace tier / chatOnly / viewedBy / viewsOwnerList）、`teammate-method-classes.json`、`src/main/bots/team-share/`。
- 终端共享：「Publish every live host terminal as a tab on attach」（`placeUnshownLiveTerminalsBestEffort`）。
- 编排跨主机：`orchestration.remote-owned-workers.v1`（「Runs the workers a paired Orca places here as its own, coordinated from that Orca」）、`orchestration.peer-mail.v1`（agent 邮件）、`orchestration.federation*.v1`。
- 运行时主机目录（`src/main/runtime/hosts/`）：`advertised-runtime-capabilities.ts`（15.7 KB）、`identity/{host-challenge-envelope.ts, runtime-environment-identity-verification.ts}`、`management/{managed-server-actions-registry.ts, managed-host-agent-hook-status-registry.ts, remote-server-updater.ts, update-restart-impact.ts}`、`migration/{orcad-migration-catalog-import.ts, runtime-orcad-migration-import.ts}`、`platform-probe/{host-descriptor.ts, host-machine-probe-parsing.ts, public-ssh-state.ts, runtime-host-machine.ts, runtime-machine-name.ts}`、`runtime-status-degradations.ts`。
- **并发写冲突/仲裁细节：未验证**（需要读 `hosts/`、`mobile-desktop-relay/` 的实现）。

### 3.5 `src/main/managed-server/`：在远端安装 / 激活 / 更新 / 迁移 orcad（目录树已核对）

- `activation/`（约 45 个文件）：激活事务与围栏——`orcad-activation-transaction.ts`、`-store.ts`、`-transitions.ts`、`-schema.ts`、`orcad-activation-lock.ts`、`orcad-activation-record.ts`、`orcad-activation-recovery.ts`、`orcad-activation-gate.ts`、`orcad-activation-fence-hold.ts` / `-scope.ts`、`orcad-candidate-launch-verdict.ts`、`orcad-candidate-preflight.ts`、`orcad-foreground-candidate-process.ts`、`orcad-incumbent-recovery.ts`、`orcad-stopped-incumbent-plan.ts`、`orcad-update-plan.ts`、`orcad-running-version-adoption.ts`、`orcad-fenced-stop.ts`、`orcad-held-fence-tokens.ts`、`orcad-gc-transaction-pins.ts`、`orcad-daemon-protocol-crossing.ts` 等。
- `install/`：`orcad-install-artifacts.ts`、`orcad-local-install.ts`、`orcad-remote-deploy.ts`、`orcad-remote-context.ts`、`orcad-remote-decommission.ts`、`orcad-host-transport.ts`、`orcad-local-host-transport.ts`、`orcad-launch-mutex-owner.ts`、`orcad-launch-ssh-session.ts`、`orcad-cross-ns-probe.ts`、`orcad-ended-pid-namespace-shell.ts`、`orcad-loopback-owner-gone-script.ts`、`orcad-node-runtime-{install-options,globs}.ts`、`orcad-deployment-target.ts`、`orcad-relaunch-probe-verdict.ts`。
- `lifecycle/`：`orcad-managed-{lifecycle,launch-session,serving,bound-port,event-window,loaded-state,migration-status,auto-update,crash-loop,recovery,rollback,update-decision,update-deferrals,update-failure-memory,version-gc,wake,bun-wake,stale-lock-reclaim,remote-stop,pairing-repair,tunnel*}.ts`、`orcad-runtime-{conversion,deployment,maintenance,status,decommission,target}.ts`、`orcad-stdio-bridge*.ts`（无法监听时用 stdio 桥）、`orcad-terminal-census-client.ts`、`orcad-tunneled-pairing.ts`、`orcad-decommission-{stop,transaction}.ts`、`orcad-idle-restart-stop.ts`、`orcad-machine-boot.ts`。
- `host-state/`：`orcad-machine-home.ts`、`orcad-machine-name-home.ts`、`orcad-state-snapshot*.ts`、`orcad-state-mutation-*.ts`、`orcad-windows-host-*.ts`、`remote-filesystem-space.ts`。
- `migration/`：`catalog/`（`orcad-migration-catalog-client.ts`、`-reference-client.ts`、`-request.ts`、`-request-budget.ts`、`-payload-capacity.ts`、`orcad-server-catalog-rows.ts`）、`cutover/`（`orcad-migration-cutover-coordinator.ts`、`-delta-plan.ts`、`-delta-move.ts`、`-conflict-guidance.ts`、`-refusal-reason.ts`、`orcad-catalog-durable-mutation.ts`、`orcad-conversion-abandon.ts`、`orcad-unreachable-setup-release.ts`）、`linking/`（`orcad-migration-repository-link.ts`、`orcad-server-{repositories,folder-workspaces,project-groups}.ts`）、`transfers/`（`orcad-migration-{blob-coordinator,chunk-client,snapshot-coordinator}.ts`）。
- 另有 `orcad-serve-update-runtime.ts`、`testing/`。

### 3.6 `src/main/ssh/`：SSH target 的实现（目录树已核对）

- 两条传输：`ssh2` 库（`authentication/ssh2-*.ts`、`connection/ssh-connection*.ts`）与系统 `ssh` 二进制（`system-transport/system-ssh-*.ts`），由 `system-transport/ssh-transport-selection.ts` 选择。
- 认证：`authentication/{ssh-auth-resolution,ssh-private-key-authentication,ssh-keyboard-interactive,ssh-agent-identity-filter,ssh-agent-sign-observer,ssh-security-key-identity,ssh-identity-file-read,ssh-credential-decline,ssh2-credential-fallback,ssh2-handshake,ssh2-module-load}.ts`。
- 配置解析：`config/{ssh-config-parser,ssh-config-include-expander,ssh-config-host-picker,ssh-config-alias-claim,ssh-config-arguments,ssh-config-path-expansion,ssh-g-config-resolution,ssh-identity-file-tokens,ssh-host-glob}.ts`。
- 连接与重连：`connection/{ssh-connect-config,ssh-connection-attempt,ssh-connection-base,ssh-connection-manager,ssh-connection-teardown,ssh-host-sleep-hold,ssh-session-limit-error,ssh-user-disconnect,multi-address-connect-error}.ts`、`connection/reconnect/{ssh-connection-reconnect,ssh-reconnect-error-classification,ssh-reconnect-ladder,ssh-connect-attempt-cancellation}.ts`、`connection/channels/{ssh-channel-open,ssh-connection-session-channels,ssh-connection-channel-lifetime}.ts`、`connection/authority/{ssh-connection-generation,ssh-provider-authority}.ts`。
- 复用与端口转发：`protocol/{ssh-channel-multiplexer,ssh-channel-multiplexer-core,ssh-multiplexer-transport-writer,ssh-multiplexer-writer-lane-scheduler,remote-frame-protocol,relay-handshake}.ts`、`port-forwarding/{ssh-port-forward,ssh2-port-forward-provider,system-ssh-port-forward-provider,forward-local-port-choice,ssh-tcp-forwarding-probe,saved-port-forward-list}.ts`（把远端 orcad 的 WS 端口转发到本地）。
- 文件与执行：`file-transfer/sftp/*`、`file-transfer/ssh-tar-*.ts`、`filesystem/ssh-remote-directory-browse.ts`、`remote-exec/{remote-exec-command,remote-host-exec,ssh-remote-commands,ssh-posix-command-wrapper,ssh-remote-powershell}.ts`、`remote-host/node-toolchain/ssh-remote-node-*.ts`（远端 Node 工具链探测/安装指引）。
- host key：`host-keys/{ssh-host-key-decision,ssh-host-key-store,ssh-host-key-verifier,ssh-known-hosts*,ssh2-host-key-verification}.ts`。
- target 注册：`targets/{ssh-target-registry,ssh-target-identity,ssh-target-id-migration,ssh-target-orcad-claims,ssh-target-orcad-dependents,ssh-target-orcad-preflight,ssh-target-route-resolution,ssh-target-runtime-ownership,ssh-connection-store,removed-ssh-target-tombstone-retention}.ts`；`runtime-access/{runtime-ssh-access,runtime-ssh-access-verification,runtime-ssh-target-fingerprint}.ts`（经 SSH 访问 runtime）；`plain-ssh-terminal/`（纯 SSH 终端会话）。

### 3.7 `orca serve`（Electron）与 `orcad` 的差别（归纳）

| | Electron `orca serve` | `orcad` |
| --- | --- | --- |
| 绑定 | `exposeNetworkByDefault`（所有网卡） | 默认 `127.0.0.1`，需 `--bind` 或配对才放开 |
| 更新 | 有 app updater（macOS 打包版因此留在 Electron） | 无 updater；由 `src/main/orcad/updates/` 的远程 updater 或 `managed-server` 管理 |
| 客户端资源 | 桌面 app 自带 Web 客户端与 speech recognizer | `--web-client-root` 指向桌面 app 的 Web 客户端 |
| 监督 | `superviseForegroundServe` | `ORCA_SERVE_SUPERVISED_ENV=1` + supervisor IPC |

## 4. Agent CLI 接入

### 4.1 总体结构

- 「Works with any CLI agent — if it runs in a terminal, it runs in Orca.」（README；列出 40+ 个，含 **DeepSeek Harness**，图标 `src/shared/agent-icons/dsh.png`）
- 两条路径：(a) **Terminal 模式**：把 CLI 当 TUI 跑在 PTY 里（`src/shared/agent-launch/catalog/tui-agent-config.ts` 的 `TUI_AGENT_CONFIG`、`getTuiAgentDetectCommands`）；(b) **Chat（native chat / structured chat）模式**：通过 **ACP（Agent Client Protocol）** 起一个 structured agent session，协议类型由 `config/scripts/acp/generate-protocol.mjs` 生成到 `src/main/acp/generated/acp-protocol.generated.ts`。
- 每 agent 一个 `src/main/<agent>/` 目录（`acp`、`agent-cli-update`、`agent-hooks`、`agent-launch`、`amp`、`antigravity`、`auggie`、`claude`、`cline`、`codebuddy`、`codex`、`codex-cli`、`command-code`、`copilot`、`cursor`、`deepseek`、`devin`、`droid`、`dsh`、`gemini`、`goose`、`grok`、`hermes`、`jcode`、`kilo`、`kimi`、`kiro`、`managed-agent-cli`、`mimo`、`minimax`、`muse`、`omp`、`openclaude`、`opencode`、`opencode2`、`pi`、`qoder`、`qoder-cn`、`qwen-code`、`zcode`）；通用层 `src/main/acp/`、`src/main/agent-launch/`、`src/main/native-chat/`、`src/main/jsonl-rpc/`、`src/main/agent-hooks/`。

### 4.2 适配器接口：`AcpLaunchSpec`（`src/main/acp/launch/acp-launch-contract.ts`）

字段（原文字段名，按职责分组）：

- 启动：`agent: TuiAgent`、`command`、`ignoreAgentCommandSetting?`、`commandSettingArgs?`、`args({ fullAccess, pluginDirs, additionalDirs?, model? })`、`userLaunchArgs?`、`env`、`fullAccessEnv?`、`processCwd?`、`scrubEnvironment?`、`privateTempDirectory?`、`sharedServer?`、`sharedToolProcess?`、`launchGate?`。
- 身份/账号/版本：`dialect: AcpDialect`、`dialectForAuth?`、`clientInfo?`、`loginCommand`、`authMethod?`、`authMethodBeforeSession?`、`signIn?`、`captureAuthSnapshot?`、`onAuthObserved?`、`classifyAuthError?`、`account: AcpAccountBinding`、`minimumVersions?`、`versionArgs?`、`installDirectories`、`managedRuntime?`、`managedRuntimeUpdatesAllowed?`、`launchAccount?`、`hostBackend?`。
- 权限：`ownPermissionGrantsFullAccess?`、`permissionModeConfig?`。
- 模型：`configuredModel?`、`configuredModelNamesEffort?`、`launchesWithModel?`、`modelDiscovery: AcpModelDiscovery`、`modelConfigFiles?`、`modelConfigEfforts?`。
- 会话：`transcriptImport`、`sessionHistory`、`resumePreference?: 'resume'`、`keepsEverySession?`、`prepareSessionStore?`、`prepareCopyStore?`、`conversationBackend?`、`sessionMeta?`、`resolveSessionMeta?`、`historyCatchUp?`、`reconcileAtRestHistory?`、`forgetAtRestHistory?`、`compaction?`、`compactSession?`、`compactionInstructions?`。
- 指令/MCP/skills：`instructions?: AcpInstructionsDelivery`（「absent, a session with any cannot start」）、`instructionsInWorkspace?`、`skillRoots?`、`ownMcpServers?`、`directBridgedMcp?`、`botToolsOff?`、`absoluteMcpCommands?`。
- 观测：`observeChildSessions?`、`observeTurnRetries?`、`textTaskHome?`。

```ts
  /** Agent-enforced modes; Orca does not answer its permission requests. */
  permissionModeConfig?: {
    /** Oldest CLI version whose ACP session advertises this selector; older supported CLIs
     *  fall back to Orca-answered Ask/Full access and refuse `auto` as too old. */
    minimumVersion?: string
    values: { ask: string } & Partial<Record<AgentChatPermissionMode, string>>
    /** `args` grants full access; its session mode can equal another mode's. */
    fullAccessAtLaunch?: true
    /** The modes govern only some requests; under full access Orca answers the rest itself. */
    fullAccessAnswersRequests?: true
    /** A reopen reports the mode the session enforces, so a matching mode is not written again. */
    reopenReportsEnforcedMode?: true
    /** Refuse `auto` with `autoPermissionUnavailable` when the session selector omits it. */
    checkAutoOffered?: true
  }
  // …
  /** How a session's standing instructions reach the agent's system prompt; absent, a session
   *  with any cannot start. */
  instructions?: AcpInstructionsDelivery
  // …
  transcriptImport: cliConversations.StructuredAgentTranscriptImport | null
  sessionHistory: cliConversations.StructuredAgentSessionHistory
  // …
  /** Prefer session/resume even when loading is supported. */
  resumePreference?: 'resume'
```

- 方言适配 `AcpDialect`（`src/main/acp/acp-dialects/acp-dialect.ts`）：`clientCapabilities`、`probesModelEfforts`、`wireEffortValue`、`linksFileMentions`、`unlistedChatModel`、`listedSelection`、`sessionInOtherFolder`、`reopenRefusedKeepSession`、`sessionLost`、`authenticationRequired`、`startupMcpServerFailure`、`promptErrorDetail`。
- 会话历史/转录导入契约（`src/main/native-chat/conversation-adoption/structured-agent-cli-conversations.ts`）：

```ts
export type StructuredAgentSessionHistory = {
  /** One CLI may own rows under several names; these also identify terminal-resume binaries. */
  rowAgents: readonly AiVaultAgent[]
  /** Terminal-resume agents when this CLI has no Session History scanner row agent yet. */
  resumeAgents?: readonly TuiAgent[]
  rowSessionId: (link: AgentSessionProviderHandleLink) => string
  /** Receives only the words before `--` unless `parseResumeAfterTerminator` is set. */
  parseResumeArgs: (args: readonly string[]) => StructuredAgentResumeInvocation | null
  /** Pass full argv including `--` when the CLI can still parse resume flags after `--`. */
  parseResumeAfterTerminator?: true
  /** Defaults to case-insensitive rowSessionId equality. */
  resumeTargetMatches?: (target: string, rowSessionId: string) => boolean
}
```

（`StructuredAgentResumeInvocation = { target: string|null; scope?: 'cwd'; opensPicker?: true }`；`StructuredAgentTranscriptImport` = `readableContext` + `accountHomeCandidates` + `conversationStore` + `admitTranscriptPath` + `findTranscript`；通用实现 `directoryTranscriptImport(...)`；resume 解析器 `resumeInvocationFromOptions(args, { targetless, markers })`、`resumeInvocationAfterMarker`、`titleSearchResumeAsTargetless`、`sessionFileResumeTargetMatches`、`sessionHistoryBinaryNames`。）

### 4.3 DSH（DeepSeek Harness）适配器 —— 重点

文件与职责（`src/main/dsh/`）：

| 文件 | 职责 |
| --- | --- |
| `dsh-acp-launch-spec.ts` | `DSH_LAUNCH_SPEC: AcpLaunchSpec`（启动命令、env scrub、指令/权限 patch、模型发现、会话历史、resume 策略） |
| `dsh-acp-mcp-commands.test.ts` | MCP 命令绝对路径相关测试 |
| `dsh-configured-model.ts` | `readDshConfiguredModel(env)`、`resolveDshHomeForEnv` |
| `dsh-home-patch.ts` | 在 DSH patch 层增删 Orca 自有 block（`applyManagedDshPatch` / `removeManagedDshPatch` / `isDshPatchFileUnappendable` / `readManagedDshHooksConfigPath`） |
| `dsh-hook-packages.ts` | 检查 DSH profile 能否加载 hooks 包（`checkDshHookPackages` / `checkRemoteDshHookPackages`） |
| `dsh-install-directories.ts`、`dsh-installation-packages.ts`、`dsh-package-manifest.ts` | 安装目录与包清单 |
| `dsh-session-transcript.ts` | DSH session JSONL → `NativeChatMessage` 解码 |
| `dsh-transcript-import.ts` | `DSH_TRANSCRIPT_IMPORT`（按 `<dshHome>/sessions/<encoded-cwd>/<session-id>/` 找 canonical 日志） |
| `hook-service.ts`、`hook-settings.ts` | DSH hooks 安装/状态/远程安装 |
| 共享 `src/shared/dsh-session-log.ts` | session 文件名解析、canonical 代选择、`dshHome`/`sessionId` 反解 |

启动方式：`dsh --profile acp`（`src/shared/agent-launch/catalog/acp-chat-command-display.ts` 的 `ACP_CHAT_COMMAND_IGNORING_TERMINAL.dsh`），`ignoreAgentCommandSetting: true`（「The terminal agent's Command setting runs `dsh-tui`, not the official `dsh` ACP server」），`minimumVersions: ['0.2.0']`，账号 `directoryAccountBinding('DSH_HOME', home => join(home, '.dsh'))`。

```ts
export const DSH_LAUNCH_SPEC: AcpLaunchSpec = {
  agent: 'dsh',
  command: ACP_CHAT_COMMAND_IGNORING_TERMINAL.dsh.command,
  // The terminal agent's Command setting runs `dsh-tui`, not the official `dsh` ACP server.
  ignoreAgentCommandSetting: true,
  args: () => [...ACP_CHAT_COMMAND_IGNORING_TERMINAL.dsh.args],
  env: {},
  fullAccessEnv: { [DSH_PERMISSION_MODE_ENV]: 'danger-full-access' },
  scrubEnvironment: (env, inherited) => scrubDshAcpEnvironment(env, inherited),
  dialect: DSH_ACP_DIALECT,
  loginCommand: agentSessionSetupFor('dsh')?.loginCommand ?? [],
  account: directoryAccountBinding('DSH_HOME', (homePath) => join(homePath, '.dsh')),
  installDirectories: dshInstallDirectories,
  minimumVersions: ['0.2.0'],
  configuredModel: (env) => readDshConfiguredModel(env),
  modelDiscovery: {
    kind: 'session',
    listingNamesConfiguredModel: false,
    inPrivateFolder: true,
    listsOnDemand: true,
    argsInSessionFolder: dshSessionFolderArgs
  },
  // …
  instructions: deliverDshInstructions,
  absoluteMcpCommands: true,
  transcriptImport: DSH_TRANSCRIPT_IMPORT,
  sessionHistory: DSH_SESSION_HISTORY,
  // DSH ACP implements session/resume without transcript replay and has no session/delete.
  resumePreference: 'resume',
  keepsEverySession: true,
  toolFreeSessionStoreArgs: (folder) => dshSessionFolderArgs(folder, [])
}
```

**权限与审批透传**：per-launch Cordis `--patch` 插件（`orca-instructions.mjs` + `orca-instructions.patch.json`），`inject: ['systemPrompt','sandboxPolicy','approval']`，`interpolate: false`；同时禁用 DSH 自带 permission 插件、注入 `orcaPermissions`；提供 `permissionPresets` 但拒绝在 DSH 侧切换；`DSH_PERMISSION_MODE` 被 scrub，仅 full access 时注入 `danger-full-access`。

```ts
      const patch = JSON.stringify([
        { id: 'permission', disabled: true },
        { insert: [{ id: 'orca-instructions', name: pluginPath }] },
        { id: 'acp', inject: ['acpAppStartup', 'orcaPermissions'] }
      ])
      // …
  if (!ctx.get('permissionPresets', false)) {
    const names = ['read-only', 'workspace-write', 'danger-full-access']
    const sandbox = (session) => ctx.sandboxPolicy.resolve({ session }).mode
    const refuseSwitch = (session, name) => {
      if (name !== sandbox(session)) throw new Error('Orca sets the permission of this chat. Change it in Orca.')
    }
    ctx.provide('permissionPresets', {
      names,
      defaultPreset: full ? 'danger-full-access' : 'workspace-write',
      resolve: (name) => {
        if (!names.includes(name)) throw new Error('Unknown DSH permission preset: ' + name)
        return { sandbox: name, approval: name === 'danger-full-access' ? 'never' : 'ask' }
      },
      // DSH saves a reported 'danger-full-access' into each subagent's log; 'custom' is its no-match value.
      current: (session) => (sandbox(session) === 'danger-full-access' ? 'custom' : sandbox(session)),
      set: refuseSwitch,
      apply: refuseSwitch
    })
  }
  ctx.provide('orcaPermissions', {})
```

（`agent/created` 钩子里：full access 时若未 unsandboxed 且 `approval === 'never'` 则追加 `approval/policy { policy: 'ask' }`；非 full 时把 unsandboxed 降回 `workspace-write`；无法套用时抛「DSH cannot apply this permission to the saved session. Start a new chat.」；`reopenNotice` 在保留了更严 sandbox 时返回 `dsh-sandbox-kept`。）

**会话恢复**：`sessionHistory.rowAgents: ['dsh']`、`rowSessionId: link.handle.nativeId`、`parseResumeArgs: resumeInvocationFromOptions(args, { targetless: [], markers: ['-r','--resume'] })`；`resumePreference: 'resume'`（「DSH ACP implements session/resume without transcript replay and has no session/delete」）；`keepsEverySession: true`；`toolFreeSessionStoreArgs` / `argsInSessionFolder: dshSessionFolderArgs`（把 listing / 无工具会话的 session 根重定向到 Orca run folder：patch `session-persistence-jsonl` root + 禁用 `session-query-sqlite`）。

**模型**：`configuredModel: readDshConfiguredModel(env)`；`modelDiscovery: { kind:'session', listingNamesConfiguredModel:false, inPrivateFolder:true, listsOnDemand:true, argsInSessionFolder }`；`modelConfigFiles` 读 `$DSH_HOME/.env`、`cordis.patch.yml`、`.credentials.yaml`、`settings.yml|yaml`、`storages/settings.json`、`profiles/acp/*`、`profiles/desktop/*`。

**方言** `DSH_ACP_DIALECT`（`src/main/acp/acp-dialects/dsh-dialect.ts`）：`clientCapabilities: { elicitation: { form: {} } }`、`probesModelEfforts: 'eager'`、`wireEffortValue`（`''` ⇄ `'default'`）、`linksFileMentions: true`（「DSH ACP renders resource links directly as `[resource_link name=... uri=...]` references」）、`unlistedChatModel` / `listedSelection`（把 `provider/model` 或唯一 bare id 解析成 DSH 的 JSON tuple id；`fastMode:'false', thinking:'false'`；退役模型映射 `deepseek-v4-flash`→`deepseek-flash`、`deepseek-v4-flash-vision-exp`→`deepseek-flash`）、错误分类：`sessionInOtherFolder`（/session cwd does not match/）、`reopenRefusedKeepSession`（/session is already active|DSH cannot apply this permission/）、`sessionLost`（/unknown session:/）、`authenticationRequired`（no api key for provider route / deepseek_api_key / unauthorized / authentication required / invalid api key / not signed in）、`startupMcpServerFailure`（`mcp-client(<name>): initial connection or tool synchronization failed`）、`promptErrorDetail`。

**转录解码**（`dsh-session-transcript.ts`）：record 类型 `session`（header：version / id / cwd / createdAt / subagent）、`session/title`、`user/message`（只认 `source.kind === 'user'`，排除注入的 context/instructions/skill）、`assistant/message`（`provider/model` 标签、token 用量）、`tool/call`（callId / name / arguments）、`tool/result`（toolCallId / content / isError）；`isDshSubagentHeader`（`origin === 'subagent'` 或 `delegationDepth > 0`）；`isSupportedDshSessionVersion`（0..4，`DSH_MAX_SUPPORTED_SESSION_FORMAT_VERSION = 4`）；`decodeDshTranscriptLine` 供「journal import 和 worker transcript reads」共用。

**转录定位**（`dsh-transcript-import.ts`）：`dshEncodedCwdBucket(cwd)` 镜像 DSH 的 `projectKey(cwd)`（分隔符→`-`，其他字符→`~XXXX`，包成 `--slug--`，最长 251），先直查 bucket 再全扫；`SESSION_ID = /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/`；`conversationStore = <accountHome>/sessions`，候选 home = 选中 home 与 `~/.dsh`。

**session 日志布局**（`src/shared/dsh-session-log.ts`）：`<dshHome>/sessions/<cwd-slug>/<session-id>/session[.vN].jsonl[.zstd]`；`parseDshSessionFileName`、`isDshSessionLogPath`、`dshSessionIdFromFilePath`、`dshHomeFromSessionFilePath`、`selectDshCanonicalGenerationFiles`（每目录取最高代号，同代号取较新 mtime、再偏向压缩）。

**hooks**（`hook-service.ts`）：`DshHookService.getStatus/install/installRemote(sftp, remoteHome)/remove`；托管脚本 `~/.orca/agent-hooks/dsh-hook.sh`（Windows `.cmd`），用 `ORCA_AGENT_HOOK_ENDPOINT` / `ORCA_AGENT_HOOK_PORT` / `ORCA_AGENT_HOOK_TOKEN` / `ORCA_PANE_KEY` POST，失败 spool；patch 文件是 flow-style sequence 时拒绝并给出改写指引；远程经 SFTP。

### 4.4 权限与审批透传（通用）

- caller scope 与拒绝规则见 2.5「权限与范围」。
- 编排审批：`orchestration.paired-worker-approvals.v1`（「Paired windows and phones read a chat's worker approvals and answer them as the person」）、`orchestration.person-approvals.v1`（client capability：「Sent by a paired window or phone, never by the orca CLI: its approvals are the person's」）、`orchestration.paired-worker-dock-owner.v1`。
- Agent hooks 是审批/状态回传的另一条通道（见 6.2）。
- `RpcMethodPermission` 全量取值见 2.5；`src/main/native-chat/` 的审批 UI 事件流：**未验证**。

### 4.5 会话恢复（通用）

- ACP `session/resume` vs load：`resumePreference`；`historyCatchUp`（reopen 时回放外部 turn）、`reconcileAtRestHistory`（对账磁盘上 provider transcript 变化）。
- Terminal 侧 resume：`StructuredAgentSessionHistory.parseResumeArgs` + `sessionHistoryBinaryNames`（匹配 `expectedProcess` 与 detect commands，含 `.exe`）。
- agent journal（`src/shared/agent-session/journal/*`）：`structuredAgentSessionSendTurn`（`src/shared/structured-agent-session-send-turn.ts`）判定一次 send 打开的是哪个 turn——`unsent` / `edited` / `pending` / `turn` / `shared` / `refused` / `none`——「so a reader can take that turn's answer and never a neighbour's」。
- `src/main/native-chat/` 目录树（已核对）：`agent-launch/`、`agent-model-catalog/`、`agent-session-attachments/`、`agent-session-journal/`、`agent-session-timeline/`、`agent-session-wire/`、`chat-deletion/`、`chat-files/`、`checkpoints/`、`conversation-adoption/`、`conversation-context/`、`conversation-files/`、`conversation-naming/`、`image-conversion/`、`mcp-apps/`、`paste-files/`、`prompt-suggestions/`、`retention/`、`transcript-decoding/`、`transcript-discovery/`、`transcript-filesystem/`、`transcript-find/`、`transcript-history/`、`transcript-streaming/`、`transcript-watching/`，以及 `session-file-resolver.ts`、`structured-chat-naming.ts`、`transcript-reader.ts`、`transcript-tail-reader.ts`、`transcript-watch.ts`、`native-chat-skill-roots.ts`。

### 4.6 Agent CLI 的进程级通道：JSONL RPC over stdio（`src/main/jsonl-rpc/`）

目录只有 8 个文件：`agent-connection.ts`、`peer.ts`、`peer-reply.ts`、`peer-limits.ts`、`peer-oversized-record.ts`、`reader-pause-holds.ts`、`timeline-lane.ts`（+ `peer.test.ts`）。这是 structured chat 的最底层传输：

- `JsonlRpcPeer(input: Readable, output: Writable, handlers, options)`（`peer.ts`）：**NDJSON**（`createIncrementalNdjsonFramer` / `encodeNdjson`，`src/shared/json-stream/main-process-ndjson-framer`），每条记录是 `{ type: string, ... }`（`z.looseObject`）；请求 id 形如 `orca-<6字节hex>-<n>`，可选请求 `orca-optional-…`；`request(command, params, options)` 返回 Promise，带超时（`jsonlRpcRequestTimeout`）、`maxPendingRequests`、`maxQueuedWriteBytes`、`maxLineBytes`（`peer-limits.ts`）；超长事件只保留前缀并回调 `onOversizedEvent`（`peer-oversized-record.ts`）；`pauseReading/resumeReading` 做背压；`ProviderStdioWriteQueue` 负责写队列；`ProviderOutputEnd` 处理输出结束。原文注释：「Transport only: a dialect owns turns, dialogs, and session handles.」
- `JsonlRpcAgentConnection`（`agent-connection.ts`）：把 `ProviderProcessLaunch | ManagedProviderProcess`（`src/main/provider-process/`）包成 peer；进程退出与流关闭分开取证（`PROVIDER_EXIT_OUTPUT_DRAIN_MS`、`afterProviderOutputDrains`、`JsonlRpcAgentExitError`、`withLostProviderOutcome`、`spawnAbsence`、`rootVerdict`）；`close()` 先发 abort 再关进程。
- 结论：Agent CLI 的 structured 通道 = **子进程 stdin/stdout 上的 NDJSON RPC**，与终端 PTY 通道并行；ACP 方言（`src/main/acp/acp-dialects/*`）建立在它之上。

### 4.7 `src/main/acp/` 目录树（已核对，中段被截断）

- `acp-dialects/`：`acp-dialect.ts`（23 KB，接口定义）、`dsh-dialect.ts` + `dsh-dialect.test.ts`，以及 antigravity / auggie / cline / codebuddy / copilot / cursor / devin / droid / gemini / goose / grok / hermes / kimi / kiro / muse / omp / opencode / qoder-cn / qwen-code 等方言与细分文件（`*-background-task*`、`*-context-usage`、`*-model-catalog`、`*-rate-limit`、`*-subagent*`、`provider-billing-refusal.ts`、`provider-reset-wait.ts`、`provider-usage-limit-ending.ts`）。
- `capabilities/acp-fork-support.ts`、`conversation-copy/{acp-conversation-copies,acp-conversation-copy}.ts`。
- `discovery/`：`acp-model-discovery-policy.ts`、`acp-model-catalog-{probe,input-stamp}.ts`、`acp-listing-{account,launch-gate,refused,session-discard,session-models,signed-out}.ts`、`acp-session-discovery.ts`、`acp-at-rest-commands.ts`。
- `session/`：`acp-structured-session-contract.ts`、`acp-tool-free-run.ts`、`children/{acp-structured-child,acp-structured-child-lifecycle,acp-stale-model-recycles}.ts`、`start/{acp-structured-handshake,acp-structured-spawn,acp-structured-start,acp-structured-start-open,acp-kept-*,acp-restart-account,acp-session-reopen-failure,acp-startup-diagnostic,acp-turns-dialect-deps,acp-unpooled-login-tracker}.ts`。
- `shared-server/`：`acp-shared-server{,-key,-lease,-lease-calls,-lease-rpc,-lease-session-open,-lease-state,-pool,-process,-relay,-retirement-guard,-session-router,-start,-temp,-types}.ts`（多个 chat 复用同一个 ACP server 进程）。
- `text-task/`：`acp-text-task{,-homes-at-launch,-launch,-policy}.ts`、`acp-warm-sidecar-{pool,turn,worker}.ts`。
- `timeline/`：`acp-agent-turns.ts`、`acp-prompt-turns.ts`、`acp-session-update.ts`、`acp-session-event-routing.ts`、`acp-session-title.ts`、`acp-timeline-{ownership,translator}.ts`、`acp-child-sessions.ts`、`acp-subagents.ts`、`acp-background-task-*.ts`、`acp-context-usage.ts`、`acp-plan-update.ts`、`acp-item-ownership.ts`、`acp-thread-goal-timeline.ts`、`acp-provisional-failure-notices.ts` 等。
- 其余（`launch/`、`history/`、`process/`、`transport/`、`generated/acp-protocol.generated.ts` 等）在输出中被截断，路径见 4.2 的 import。

### 4.8 `src/shared/agent-launch/` 目录树（已核对）

`catalog/`（`tui-agent-config.ts` 17.5 KB、`tui-agent-config-types.ts`、`tui-agent-detection-commands.ts`、`tui-agent-display-names.ts`、`tui-agent-selection.ts`、`tui-agent.ts`、`acp-chat-command-display.ts`、`agent-cli-installation-problem.ts`、`pi-agent-kind.ts`、`quick-workspace-agent-selection.ts`）、`choices/`（`agent-choice-*.ts`、`agent-launch-*.ts`（含 `agent-launch-dsh-overrides.test.ts`）、`resume-launch-recipe.ts`、`structured-native-chat-launch-route.ts`、`tui-agent-launch-defaults.ts`）、`contracts/`（`agent-launch-intent.ts` 12.7 KB、`agent-launch-operation.ts`、`agent-launch-runtime-capability.ts`、`agent-launch-surface.ts`、`agent-launch-{tab-publication,tab-closed,pane-already-live,replay-refusal,session-already-exists,target-forbidden}.ts`、`agent-pane-launch-request.ts`、`workspace-launch-kind.ts`）、`environment/`、`installation/`（`agent-cli-update*.ts`、`managed-agent-command-token.ts`、`managed-runtime-install.ts`）、`permissions/`（`agent-chat-permission-*.ts`、`agent-full-access-*.ts`、`agent-permission-{args,env}.ts`、`agent-workspace-trust-*.ts`、`claude-root-bypass-launch.ts`、`codex-*`、`copilot-*`、`grok-*` 等）、`picker/`、`plugins/opencode/`、`startup/`（`agent-command-*.ts`、`agent-executable-args.ts`、`agent-prompt-injection.ts`、`agent-resume-*.ts`、`tui-agent-{launch-command,resume-startup,startup,startup-shell}.ts`、`readiness/`、`setup-*.ts` 等）。

## 5. 编排

### 5.1 实体模型（从类型与注释归纳）

- **Run**（`runId`）：一次编排运行；`worker-start` 在 coordinator 没有 Run 时可隐式创建并绑定（`orchestration.worker-start-implicit-run.v1`）；coordinator 绑定它创建/用过的每个 Run（`orchestration.retained-run-bindings.v1`）。
- **Task**（`taskId`）：Run 下的任务，有 title / display name；`orchestration.taskUpdate`（worker-only 被动 `--note` 写到 `dispatch_contexts`）。
- **Dispatch**（`dispatchId`）：把 Task 派给一个 worker 的生命周期单位；`working` = Dispatch 仍 open 且进程活着（即使 agent 在等待）；settled 后 `settledAt`。
- **Worker**：跑某个 agent（claude / codex / dsh …）的进程，可能在 terminal pane（`paneKey`）或 native chat（`chatSessionId`）；有 mailbox `address`；`liveness: 'live'|'unverifiable'|'exited'`（「contact loss is never read as an exit」）；`host: 'local'|'remote'` + `hostEnvironmentId`；`worktreeId`。
- **Message**：agent mail（`orchestration.peer-mail.v1`、`peer-mail-types.v1`、`peer-bot-mail.v1`、`peer-mail-files.v1`、`teammate-peer-mail.v1`）；`orchestration.send`（`--interrupt`、`--delivery immediate`）；`orchestration.check`（可指定 Dispatch）。
- **Decision gate**：`OrchestrationSubjectKind` 含 `gate`；「A gate can't open while its task's worker runs, so a live worker's open question is always an ask」；worker 的 `pendingQuestion` = 「asked its coordinator, or awaits its decision」。
- **ask**：`orchestration.ask`（长轮询 'ask' 类，默认阻塞至 600s；`orchestration.ask-returns-at-once.v1` 可记录问题后立即返回，答案作为 Dispatch mail 到达）。
- `orchestration.sessionWorkers`（`src/shared/orchestration-session-workers.ts`）：`ORCHESTRATION_SESSION_WORKERS_METHOD = 'orchestration.sessionWorkers'`，摘要上限 280，最多 50 个；主机通过 `orchestrationSessionWorkersChanged` 通知。

```ts
export type OrchestrationSessionWorker = {
  dispatchId: string
  taskId: string
  runId: string
  /** The Task's title, else its display name, else its id. */
  title: string
  /** The agent the worker runs, e.g. `claude` or `codex`; null when the host never named one. */
  agent: string | null
  state: OrchestrationSessionWorkerState
  /** The agent's own reported state while its process is live; `unknown` without a fresh report. */
  activity?: OrchestrationSessionWorkerActivity
  /** Its turn ended while its own background tasks still run: since when, and what they run. */
  backgroundWait?: { since: number; commands: string[] }
  /** The worker asked its coordinator, or awaits its decision, and has no answer yet. */
  pendingQuestion?: boolean
  /** The execution host's own verdict; contact loss is never read as an exit. */
  liveness: 'live' | 'unverifiable' | 'exited'
  /** Where the worker runs, relative to the host that answered. */
  host: 'local' | 'remote'
  /** The paired server a remote worker runs on, as the answering host names it. */
  hostEnvironmentId?: string
  worktreeId: string | null
  /** The mailbox address the worker sends from (its terminal or chat handle). */
  address?: string | null
  /** The worker's terminal pane, when it runs in a terminal. */
  paneKey: string | null
  /** The worker's chat session, when it runs in a native chat. */
  chatSessionId: string | null
  /** The Task's recorded result, clipped; absent from older hosts. */
  summary?: string | null
  /** Passive live status recorded via `orchestration task-update --note`. */
  progressNote?: string | null
  progressUpdatedAt?: number | null
  /** Epoch ms the Dispatch started. */
  startedAt: number
  /** Epoch ms the Dispatch settled; null while it runs. */
  settledAt: number | null
}
```

（`OrchestrationSessionWorkerState = 'working' | 'completed' | 'failed' | 'stopped' | 'unverifiable'`；`workerResultSummary` 解析 JSON `{subject, body}`，优先 body，截到 280；`sessionWorkerNeverStarted`、`sessionWorkerAsksCoordinator`、`sessionWorkerIsWorking` 等谓词供 UI 判断。）

### 5.2 访问控制与幂等（`src/main/runtime/rpc/methods/orchestration/access/orchestration-method-access.ts`）

- 「One access declaration on every orchestration method, checked where its handler runs; the registry refuses an orchestration method without one.」
- `OrchestrationAccessKind = 'reads' | 'writes' | 'localOnly'`（localOnly：reset、Run binding、federation wire）。
- `OrchestrationSubjectKind = 'dispatch' | 'task' | 'message' | 'gate' | 'run' | 'worker' | 'party' | 'session' | 'request' | 'conversation'`。
- caller 字段 `from` / `terminal` / `callerTerminalHandle`；pane 字段 `terminalPaneKey` / `senderPaneKey`；server 字段 `on`（`--on`）。
- `checkOrchestrationAccess`：peer caller → `checkPeerAccess(access, params, ctx.runtime.getOrchestrationDb(), caller)`；本地 caller → `refusePeerAddressClaim` + `withRestartResumedCaller`（「A worker resumed after a restart reports as the terminal it runs in now」）；`refuseServerCallFromPeerRun`。
- `defineOrchestrationMethod(spec)`：`access` + `replay` + `handler(params, ctx, grant)`；`ctx.replayedMutationReceipt !== undefined` 时走 `replay(params, ctx)` 返回原 receipt（「an accepted call is never authorized again」）。`runsOrchestrationAccessCheck` 用 WeakMap 校验 handler 与声明配对。
- 契约版本（`src/shared/orchestration/orchestration-runtime-capabilities.ts`）：`ORCHESTRATION_CONTRACT_VERSION = 1`；`ORCHESTRATION_REPLAY_ONLY_CONTRACT_VERSION = 2`（保留；「Contract 1 admitted only as a replay or join of an existing receipt, for a worker_done retry after a timeout that may have been delivered」）；federation control-mail 协议 v2、lifecycle settlement 协议 v3。
- 变更幂等（`RpcContext`）：`orchestrationMutation { callerFingerprint, requestId, method, payloadHash }`、`checkpointMutationReceipt`、`markMutationEffectPossible`、`markWorkerDoneMutationEffectFree`、`recordMutationReceipt`。
- 能力清单（节选）：`orchestration.federation.v1`、`federation-control-mail.v1`、`federation-lifecycle-settlement.v1`、`federation-structured-read.v1`、`federation-fleet-snapshot.v1`、`federation-release-archive.v1`、`worker-stop-verdict.v1`、`worker-stop-helpers.v1`、`worker-launch-preferences.v1`、`worker-auto-release.v1`、`worker-keep-open.v1`、`worker-start-implicit-run.v1`、`retained-run-bindings.v1`、`worker-turn-stop-reports.v1`、`ask-returns-at-once.v1`、`paired-worker-approvals.v1`、`paired-worker-dock-owner.v1`、`person-approvals.v1`（client）、`replay-only-retry.v1`、`contract.v1`、`peer-mail.v1`、`peer-mail-types.v1`、`peer-bot-mail.v1`、`peer-mail-files.v1`、`remote-owned-workers.v1`、`chat-lineage.v1`、`client-agent-asks.v1`、`teammate-peer-mail.v1`、`task-update-note.v1`、`send-interrupt.v1`/`.v2`、`send-delivery-mode.v1`、`check-dispatch.v1`。
- **实现文件位置**（已确认）：`src/main/runtime/orchestration/`（含 `federation/peer-mail/lazy-peer-mail-relay.ts`、`terminal-authority/orchestration-compatibility-authority.ts`、`addressing/orchestration-caller-identity.ts`）、`src/main/runtime/rpc/orchestration/`、`src/main/runtime/rpc/methods/orchestration/access/{orchestration-method-access.ts, peer-run-access.ts, restart-resumed-caller.ts}`、`src/shared/orchestration/`（`orchestration-compatibility-evidence.ts`、`orchestration-runtime-capabilities.ts`）、`src/shared/orchestration-session-workers.ts`、`src/main/bots/`、`src/cli/*-eval/`（`pnpm eval:bot-orchestration`）。目录树与各方法文件见 5.6。

### 5.3 worktree

- 类型（`src/shared/worktree/types.ts`）：`Worktree.id = ${repoId}::${path}`；`GitWorktreeInfo { path, head, branch, isBare, isSparse?, locked?, lockReason?, prunable?, prunableReason?, isMainWorktree, removalError?, removing?, removalRecorded? }`；`WorktreeOwnership = 'orca-managed' | 'external' | 'unknown-legacy' | 'agent-scratch'`；sparse checkout（`sparseDirectories`、`sparseBaseRef`、`sparsePresetId`）、`baseRef`、`pushTarget`、`priorWorktreeIds`、`orchestrationProvenance { taskId, orchestrationRunId? }`、`botOwner`、`taskFolderId/Root/Members`、`hostId` / `runtimeOwnerEnvironmentId`、`ephemeralVmCheckoutMode`。
- 发现：`DetectedWorktreeListResult { repoId, repoKind: 'git'|'folder', authoritative, source: 'git'|'metadata-fallback'|'session-fallback', worktrees, unavailableReason?, failureKind?, catalogVersion?, workspaceMetadata?: { epoch, seq }, wslDistroStopped? }`。
- RPC 参数（`src/shared/rpc-contract/workspaces/worktree-params.ts`，zod + `lazyZodSchema`）：`WorktreeSet`（元数据更新，含 `sparseDirectories`、`parentWorktree`、`crossStoreParent`（能力 `worktree.lineage.crossMachine`）、`botOwner`、`noParent`、`ifParentWorkspace`）、`WorktreeRemove`（`deleteBranch`、`hostId`、`force`、`allowUnverifiedPtyStop`、`runHooks`、`allowFailedArchiveHook`、`waitForBackgroundRemoval`、`approvedNestedWorktrees`、`destroyHost`、`requireMissingCheckout`、`replyBeforeCallerStop`）、`WorktreeArchive`、`WorktreeRestore`（`setupDecision: run|skip|inherit`）、`WorktreePreviewNestedRemoval`、`WorktreeForceDeleteBranch`、`WorktreeResolvePrBase`、`WorktreeResolveMrBase`。
- 相关目录：`src/shared/worktree/{catalog,identity}`、`src/shared/workspace-setup/`（含 `orca-yaml-hook-types.ts`）、`src/shared/new-workspace/`、`src/shared/folder-workspaces/`、`src/shared/workspace-cleanup/`、`src/main/workspaces/`、`src/main/git/`、`config/scripts/worktree-storage/reclaim-worktree-space.mjs`、`build:worktree-cow-clone`（原生 CoW 克隆）。
- **`sharedDirectories` 与 `.worktreeinclude`：在已读的 `Worktree` 类型、`worktree-params.ts`、`worktree-create-params.ts` 中都没有出现**；目录树核对结论见 5.7。

### 5.4 哪些值得移植到 Rust

- 值得：实体模型（Run/Task/Dispatch/Worker/Message/gate/ask）与 `orchestration.sessionWorkers` 投影；每方法 access 声明 + registry 强制；mutation receipt / replay / 幂等；能力协商（`orchestration.*.v1` 字符串能力）；worker 生命周期判定（Dispatch 生命周期 ≠ agent 自报状态；`liveness` 三态；contact loss ≠ exit）；worker 自动释放/保持打开（`worker-auto-release`、`worker-keep-open`、`workerAutoClose`/`workerKeepOpen`）；跨主机 peer mail 与 remote-owned workers（若 sujinn 要多机）。
- 需要重写/谨慎：federation wire（control-mail v2 / lifecycle settlement v3）、legacy coordinator 兼容（`legacyCoordinatorRunId/Authority`、`revalidateLegacyCoordinator`）、teammate 视图路由。

### 5.5 Coordinator 与 Decision gate（已读源码）

`src/main/runtime/orchestration/coordinator/coordinator.ts`（原文要点）：

- `CoordinatorOptions { spec, coordinatorHandle, pollIntervalMs?, maxConcurrent?, worktree?, onLog? }`，默认 `DEFAULT_POLL_MS = 2000`、`MAX_CONCURRENT_DEFAULT = 4`。
- 阶段 `phase: 'decomposing' | 'dispatching' | 'monitoring' | 'merging' | 'done'`；`run()` 先 `db.createCoordinatorRun(...)` 再 `executeLoop(runId)`；`runFromExistingRun(runId)` 供 RPC 立即返回 run id 后在后台跑。
- 每 tick：`processMessages()` → `processEscalations()` → `reblockTasksWithPendingGates(db)` → `dispatchReadyTasks()` → `checkConvergence()`。
- 消息类型：`worker_done`（`workers/lifecycle/lifecycle-reconciliation` 的 `reconcileLifecycleMessage`）、`escalation`（`escalation/coordinator-escalation-triage` 的 `applyEscalationToDispatch`，可触发 circuit breaker）、`decision_gate`（`openDecisionGateFromMessage`）、`status`（仅日志）；`dispatch` / `heartbeat` / `handoff` / `merge_ready` / `question` 被忽略；处理后 `db.markAsRead(ids, { kind: 'orca' })`。
- 收敛：`evaluateDagConvergence(db, onLog)`（`coordinator-dag-convergence.ts`）；最终状态只有在未 stop、无 failed、且 `pending/ready/dispatched/blocked` 计数全为 0 时才是 `completed`，否则 `failed`。
- `decompose()` 目前只校验任务已预先创建：「Tasks must be pre-created until decomposition is implemented」/「Create tasks with orchestration.taskCreate before running the coordinator」。
- 派发：空闲槽位 = `maxConcurrent − dispatched`；`listAvailableWorkerTerminals` 过滤掉 coordinator 自己、未连接、不可写、`takesNewWork(db, …)` 为假的终端；没有终端时每 tick 最多新建一个（标题 `Worker: <spec 前 40 字符>`）；每 tick 只探测一次 worktree drift。

`coordinator/dispatch/coordinator-task-dispatch.ts`：`TaskDispatchResult = 'dispatched' | 'dispatched-unobserved' | 'stale-base-refused'`；stale-base 守卫（`DISPATCH_STALE_THRESHOLD`、`parseAllowStaleBaseFromSpec`，任务 spec 里可写 `allow-stale-base: true`）；`db.createDispatchContext({ taskId, assigneeHandle, assigneePaneKey, launchTokenHash, processIncarnation, hostScope, creator: { kind: 'system', starter }, maxDepth })`；`buildDispatchPreamble({ taskId, dispatchId, canDispatchSubWorkers: dispatch.depth < maxDepth, taskSpec, coordinatorHandle, workerHandle, devMode, …cliTarget, baseDrift })`；已解决的 gate 以 `--- DECISION GATE RESOLVED ---` 附在 preamble 后；Windows 走 brief pointer（`dispatch-brief-delivery`）；`sendAgentTurn({ kind: 'terminal', runtime, handle, turn: { purpose: 'dispatch-preamble' | 'dispatch-brief-pointer', body, operationId: dispatch.id } })`；`isAgentPromptStalledError` → `dispatched-unobserved`（「an unobserved turn must not requeue the preamble or revoke worker_done authority」）；其他错误 → `db.failDispatch`，若 `circuit_broken` 则回调 `onCircuitBroken`。

`coordinator/decision-gates/coordinator-decision-gates.ts`：`openDecisionGateFromMessage(db, msg, onLog)` 校验 payload 的 `taskId` / `dispatchId` / `question` 后 `db.createGate({ taskId, question, options, requester: { handle, paneKey, dispatchId } })`，日志 `Task <id> blocked on decision gate`；`consumer_fenced` / `task_not_startable` / `lifecycle_not_found` 时拒绝；`reblockTasksWithPendingGates(db)`：「Only explicit human gate resolution may unblock these approval checkpoints.」

RPC 方法（`src/main/runtime/rpc/methods/orchestration/gates/gates.ts`）：`orchestration.run`（`localOnly`，立即返回 `{ runId, status: 'running' }`，同一 DB 只允许一个 active run）、`orchestration.runStop`、`orchestration.gateCreate`（`localOnly`，caller `from`，targets `{ task: 'task', run: 'run' }`，rule `gateCreateAccess`）、`orchestration.gateResolve`（`writes`，target `{ id: 'gate' }`，rule `gateResolveAccess`）、`orchestration.gateList`（`reads`，`collection: true`，rule `inspectedRunAccess`）。参数契约 `src/shared/rpc-contract/orchestration/orchestration-gates-params.ts`：`RunParams { spec, from?, pollIntervalMs?, maxConcurrent?, worktree? }`、`GateCreateParams { task, question, options?, from?, run? }`、`GateResolveParams { id, resolution, from?, run? }`、`GateListParams { task?, status?: 'pending' | 'resolved' | 'timeout', from?, run? }`。

嵌套深度（`src/shared/orchestration/workers/nested-worker-depth.ts`）：`NESTED_WORKER_MAX_DEPTH_DEFAULT = 4`（旧默认 1 一次性迁移到 4）、`ROOT_DISPATCH_DEPTH = 0`、错误码 `nested_worker_depth_exceeded`；「Only the desktop app may write it … so workers cannot raise their cap」。

### 5.6 编排实现文件清单（目录树已核对）

- `src/main/runtime/orchestration/`：`addressing/`（`orchestration-caller-identity.ts`、`orchestration-party.ts`、`orchestration-party-location.ts`、`orchestration-admission.ts`、`orchestration-fleet-agent-status-snapshot.ts`、`role-mailbox-reader.ts`、`session-party-reader.ts`、`groups/`、`session-lineage/`）、`coordinator/`（见 5.5）、`crew/`（约 45 个 `crew-*.ts` + `orchestration-dispatch-context.ts`、`orchestration-projection-*.ts`、`presentation-dispatch-index.ts`、`runtime-agent-orchestration-*.ts`、`runtime-crew-read-model.ts`、`worker-approval-stream.ts`）、`db/`（`attach-orchestration-db-methods.ts`、`attempt-observation-*.ts`、`bot-groups/`、`bot-requests/`、`schema/`（`migrate-v35…v58.ts`、`migrate.ts`、`orchestration-schema-version-skew.ts`、`worker-dock-schema.ts`）、`tasks/`（`task-store.ts`、`task-start-claim.ts`、`task-status-*.ts`）、`worker-dispatch/`（`worker-dispatch-{start,stop,state,stage,settlement,outcome,authority,abandon}.ts`、`worker-created-worktrees.ts`、`worker-restart-resume.ts`、`worker-terminal-{claim,recovery}.ts` 等）、`worker-terminal/`（约 30 个：listing、release、auto-release、transfer、archive、retain、user-keep…）、`worker-presence/`、`dock/`、`db/worker-dock-*.ts`；中段被截断的还有 `federation/`、`terminal-authority/`、`workers/`、`turn-delivery/` 等（路径见 5.2 的 import）。
- `src/main/runtime/rpc/methods/orchestration/`：`access/{orchestration-method-access,peer-run-access,restart-resumed-caller,run-access-rules,worker-approval-access}.ts`、`caller-show.ts`、`chat-assignee-admission.ts`、`chat-task-delivery.ts`、`crew-methods.ts`、`federation/`（`peer-mail-{methods,agent-store,askers,bot-delivery,return-method}.ts`、`peer-run-methods.ts`、`client-asks*.ts`、`paired-server-ask-*.ts`、`teammate-peer-mail.test.ts`）、`gates/gates.ts`、`messaging/`（`ask-methods.ts`、`check-{methods,direct,mail,run,worker,own-direct-mail,audience-classifier,direct-audience,mail-audience,mail-reconciliation,run-pending-mail,worker-mailbox-input}.ts`、`bot-*.ts`、`client-ask-*.ts`、`dispatch-mailbox-fence.ts`、`finished-worker-mail.ts` 等）、`worker/`（`worker-{start-method,stop,control,release,keep-open,list-method,methods,transcript,approval-answer,abandon-warning}.ts`、`session-worker*.ts`、`start/{admission,launch,placement,readiness}/…`（含 `worker-worktree-creation.ts`、`worker-start-agent-placement.ts`、`worker-placement-topology.ts`、`deliver-worker-dispatch-preamble.ts`、`worker-start-readiness-settlement.ts`）、`stop/{single-worker-stop,awaiting-worker-stop,structured-worker-dispatch-stop,worker-stop-archive,worker-stop-remote-receipt}.ts`）；中段被截断的还有 `runs/`（`dispatch-creator`）、`tasks/` 等。
- `src/shared/orchestration/`：`approvals/{worker-approval-payload,worker-approval-record,worker-approval-time-left}.ts`、`dock/worker-dock.ts`、`fleet/orchestration-fleet-*.ts`、`mailbox/`（`agent-sender-*.ts`、`orchestration-{ask-timeout,check-output,message-wait-timeout,party-identity,report-follow-up,agent-reference}.ts`、`agent-status-rule.ts`、`background-wake-sender.ts`、`reply-subject.ts`、`sender-address-name.ts`、`paired-sender-name.ts`）、`workers/{nested-worker-depth,worker-auto-close,worker-settings,worker-terminal-host-scope,worker-activity-badge,dispatch-brief-pointer,dispatched-worker-attention,orca-dispatch-status-prompt,orchestration-worker-{output,start-prompt-budget,stop-receipt,transcript},structured-worker-handle}.ts`、`orchestration-{caller-status,compatibility-evidence,crew,dispatch-refusal-contract,federation-error-codes,mutation-request,removed-work,retry-request-id,rpc-contract,runtime-capabilities,session-caller-codes,task-cancellation,task-display,task-summary,timing-budgets}.ts`、`displaced-coordinator.ts`、`progress-note-age.ts`、`remote-owned-wire.ts`。
- `src/shared/rpc-contract/orchestration/`（`orchestration-gates-params.ts` 等）。

### 5.7 worktree 创建与 setup hooks（已读源码）

- 创建参数 `WorktreeCreate`（`src/shared/rpc-contract/workspaces/worktree-create-params.ts`）关键字段：`repo`、`repoHostId`、`name` / `nameWasGenerated`、`baseBranch`、`selectedGitMemberIds` / `memberBaseBranches`（多 repo TaskFolder）、`branchIntent: 'open-existing' | 'open-existing-v2' | 'create-new' | 'create-exact'`、`sparseCheckout { directories, presetId }`、`pushTarget`、`runHooks` / `activate` / `navigation`、`parentWorkspace` / `parentWorktree` / `crossStoreParent` / `noParent` / `cwdParentWorktree`、`orchestrationContext { parentWorktreeId, orchestrationRunId, taskId, coordinatorHandle }`、`setupOnly` / `setupDecision` / `approvedSetupHash(es)`、`startupCommand` / `startupAgent` / `startupPrompt` / `startupAgentArgs` / `startupLaunchPreferences`、`clientMutationId` / `clientMutationReplayOnly` / `creationId`（幂等）、`automationProvenanceRequest` / `cliProvenanceRequest`。
- `CreateWorktreeResult`（`src/shared/worktree/create-types.ts`）：`worktree`（含 `parentWorktreeId` / `childWorktreeIds` / `lineage`）、`setup` / `setupReceipt { requested, hookFound, startupPolicy: 'start-immediately' | 'wait-for-setup', state: 'running' | 'skipped' | 'not_configured' | 'spawn_failed', unapprovedSharedSetupSkipped? }`、`defaultTabs`、`setupTrustMismatch`、`baseFallback`、`localBaseRefRefresh` / `localBaseRefUpdateSuggestion`、`startupTerminal`、`timing`（含 `preparedCheckout` 命中/未命中）；`RemoveWorktreeResult`（`branchDeleteOutcome`、`preservedBranch`、`archiveHookOverride/Ran/Skipped`、`replacementCheckoutAtPath` 等）。
- setup / archive hooks 来自仓库里的 `orca.yaml`（`src/main/workspace-hooks/`）：`hooks.ts`、`effective-hook-config.ts`、`create-source-setup-hooks.ts`、`created-worktree-setup-trust.ts`、`archive-hook-config-lookup.ts`、`archive-project-env.ts`、`checkout-only-archive-hook.ts`、`devcontainer-setup.ts`、`setup-runner-script-text.ts`、`worktree-runner-script.ts`、`folder-setup-runner-files.ts`、`issue-command-file.ts`、`hook-orca-cli-env.ts`、`workspace-hook-inspection.ts`。
- 无人值守创建（编排 worker）不能弹审批：`resolveUnattendedSetupLaunch`（`effective-hook-config.ts`）只在用户已批准（always-trust 或 hash 匹配）或策略为 `local-only` 时运行共享 `orca.yaml` hooks，否则 `skip` 并标记 `skippedUnapprovedSharedHooks`；`commandSourcePolicy` 决定用 committed `orca.yaml`、本地 Settings 脚本还是两者（`local-only` / `run-both` / 默认 shared）。
- **`sharedDirectories` 与 `.worktreeinclude`：在 `src/shared/worktree/**`、`src/shared/rpc-contract/workspaces/**`（含 `worktree-create-params.ts`）、`src/main/workspace-hooks/**` 的目录树与已读源码中都没有出现。** Orca 对应的能力是 **sparse checkout**（`sparseCheckout.directories` / `Worktree.sparseDirectories` / `sparsePresetId`，实现 `src/shared/worktree/creation/sparse-directory-paths.ts`、`sparse-preset-*.ts`）、**setup/archive hooks + 内容哈希信任**（`approvedSetupHash`）、**多 repo TaskFolder**（`taskFolderMembers`）与 **prepared checkout 缓存**（`PreparedCheckoutOutcome`）。GitHub code search 需要认证（401），无法做全仓内容检索，因此「仓库其他角落是否有这两个名字」标为**未验证**。

## 6. 记忆与 hooks

### 6.1 Bot 记忆（Markdown）

- README：「Bot Memory in Markdown: a bot's soul and memory are plain Markdown files (`SOUL.md`, `MEMORY.md`) you can read and edit.」
- `src/shared/bot-soul.ts`：`starterSoul(name)` 生成 `# <name>` + starter 行；`isStarterSoul`；`soulDescription`（第一段非标题段落，starter 行不算）。
- `src/shared/bot-memory-line-kinds.ts`：行首词决定类型；`isOwnerKind`（只有 owner 的话能改/退役）；`hasStandingWords`；`isOwnerRuleLine`；`isProtectedBotMemoryLine`（清理/合并不得动的行）。

```ts
export const BOT_MEMORY_KINDS = ['rule', 'preference', 'decision', 'lesson', 'fact'] as const
export type BotMemoryKind = (typeof BOT_MEMORY_KINDS)[number]

export const BOT_MEMORY_KIND_WORDS: Record<BotMemoryKind, string> = {
  rule: 'Rule',
  preference: 'Prefers',
  decision: 'Decided',
  lesson: 'Lesson',
  fact: 'Fact'
}
// …
const KIND_PREFIX = /^(rule|prefers|decided|lesson|fact)(?:\s*\(([^()]{1,40})\))?\s*:\s*/i

/** A fact's kind and project scope from its leading word; null kind: an untyped (legacy) line. */
export function botMemoryLineKind(text: string): {
  kind: BotMemoryKind | null
  scope: string | null
} {
  const typed = KIND_PREFIX.exec(text.trim())
  return typed
    ? { kind: KIND_OF_WORD.get(typed[1].toLowerCase()) ?? null, scope: typed[2]?.trim() || null }
    : { kind: null, scope: null }
}

/** Kinds only the owner's own words may change or retire. */
export function isOwnerKind(kind: BotMemoryKind | null): boolean {
  return kind === 'rule' || kind === 'preference' || kind === 'decision'
}
```

- `src/shared/bot-memory-fences.ts` + `bot-memory-anchors.ts`：MEMORY.md 里的代码围栏感知（`BOT_MEMORY_FENCE = /^\s*(`{3,}(?![^`]*`)|~{3,})/`、`botMemoryFenceOpeners`、`insertBotMemoryNonFenceLine`），`botMemoryPutBack` 把 fact 放回它跟随的那一行之后、绝不放进围栏。
- 其他：`bot-memory-lines.ts`（15 KB）、`bot-memory-fact-line.ts`、`bot-memory-line-fact.ts`、`bot-memory-quick-add.ts`；服务端在 `src/main/bots/`（`bot-memory-tidy-up.ts` 16.6 KB、`bot-memory-tidy-up-draft.ts` 等）与 `src/main/runtime/rpc/methods/bots-memory.ts`。**注意：`src/main/memory/` 不是 agent 记忆**，而是进程/系统内存（`agent-process-registry.ts`、`collector.ts`、`host-memory.ts`、`main-memory-spike-capture.ts`、`process-index.ts`、`pty-registry.ts`、`system-memory-pressure.ts`、`workspace-memory-series.ts` 等）。
- 结论：Orca 的「记忆」是**可读可编辑的 Markdown + 保守的行级合并规则**，不是向量库/六层记忆；sujinn 的六层记忆若要借鉴，可移植的是「owner 规则行保护 + 围栏感知回填 + 类型化行首」这套确定性规则。

### 6.2 Agent hooks

- 目标 agent（`src/shared/agent-hook-listener/configuration/agent-hook-types.ts`）：`AGENT_HOOK_TARGETS` = claude, openclaude, codex, qoder, qoder-cn, qwen-code, codebuddy, gemini, antigravity, amp, cursor, droid, command-code, grok, copilot, hermes, devin, kimi, muse, zcode, **dsh**, jcode, kiro。
- 状态模型：`AgentHookInstallState = 'installed'|'not_installed'|'partial'|'error'|'skipped'`；`AgentHookInstallFailureKind = 'parse'|'read'|'write'|'race'|'version'`；`AgentHookInstallSkipReason = 'agent_disabled'|'cli_not_found'|'cli_presence_unknown'|'hooks_disabled'|'not_consented'`；`AgentHookInstallStatus { agent, state, configPath, additionalConfigPaths?, managedHooksPresent, hasManagedEntries?, detail, skipReason?, errorCode?, failureKind? }`；远程主机 `ManagedHostAgentHookStatus { environmentId, environmentName, sshTargetId, state: 'available'|'unavailable'|'unsupported', enabled?, statuses?, detail? }`；`AgentHooksStatusResult { enabled, statuses, managedHosts? }`。
- 协议：`ORCA_HOOK_PROTOCOL_VERSION = '1'`；`ORCA_HOOK_RAW_JSON_TRANSPORT = 'raw-json-v1'`（「absence means the listener predates raw-JSON metadata headers, so managed scripts must keep using form posts」）。
- 传输：hook 脚本从 `ORCA_AGENT_HOOK_ENDPOINT` 文件加载端点凭据（「Refresh endpoint credentials for PTYs that outlive an Orca restart」），用 `ORCA_AGENT_HOOK_PORT` / `ORCA_AGENT_HOOK_TOKEN` / `ORCA_PANE_KEY` POST；DSH 会 scrub KEY/TOKEN 变量，所以脚本先从 spawn 时设的别名恢复（`src/shared/agent-hook-listener/transport/agent-hook-scrub-safe-env.ts`）；失败时 spool。
- 安装实现（`src/main/agent-hooks/installation/`）：`commands/windows-agent-hook-post-command.ts`、`configuration/hooks-json-write.ts`（原子写 + 备份 + 保留权限）、`scripts/managed-hook-script-write.ts`、`scripts/managed-hook-script-refresh.ts`、`scripts/hook-stdin-contract.ts`、`scripts/hook-post-command.ts`、`remote/hook-text-files-remote.ts`（SFTP）、`scripts/managed-script-write-remote.ts`。
- DSH 的 hooks 是 patch 层里的 Orca 自有 block（见 4.3）。
- WSL：`bench:wsl-hook-relay-reattach`；`src/wsl-guest/`（转发 agent hooks 到 Windows）。
- `src/main/agent-hooks/` 目录树（已核对）：`README.md`（13.5 KB，权威说明）、`first-work/`（首次工作分支改名）、`identity/`（`agent-identity-*.ts`、`pane-agent-identities.ts`、`sleeping-agent-records.ts`）、`installation/`（`agent-hook-{birth-proof,enable-result,failure-sink,host-settings,settings-transition,uninstall}.ts`、`agent-home-login-shell.ts`、`local-agent-cli-presence.ts`、`local-agent-hook-footprint*.ts`、`commands/`（POSIX / Windows cmd / PowerShell / native hook 命令与 ownership 匹配）、`configuration/`（`hooks-json-{read,write,write-async,remote}.ts`、`hook-config-{schema,write-path}.ts`、`managed-hooks-json-events.ts`、`managed-toml-ownership.ts`）、`locking/`）、`server/`（hook server：`server-status-*.ts`、`server-state*.ts`、`server-row-ownership.ts`、`server-tab-cleanup.ts`、`server-tmux-status.ts`、`terminal-model-waits.ts`、`unproven-agent-exits.ts`、`user-ended-agents.ts`）、`tool-events/`（`agent-tool-call-reader.ts`、`agent-tool-input-cache.ts`、`agent-tool-plugin-hooks.ts`）、`transport/`、`window/`、`wsl-relay/`（`wsl-hook-relay-{launch,link,manager,reattach,recovery,sentinel,state,state-machine,idle-stop,guest-install,deps}.ts`、`wsl-guest-plugin-install.ts`）。
- `src/shared/agent-hook-listener/` 目录树（已核对）：`configuration/`（`agent-hook-types.ts`、`agent-hook-consent.ts`、`agent-status-hooks-setting.ts`、`managed-agent-hook-targets.ts`）、`hook-envelope.ts`、`listener-{event,limits,state}.ts`（17 KB）、`normalization/normalize-hook-payload.ts`、`presence/`（`agent-hook-owner-presence.ts`、`agent-hook-presence-transition.ts`、`hook-process-root-evidence*.ts`、`tmux-*.ts`）、`providers/<agent>/<agent>-events.ts`（amp、antigravity、claude、codex、copilot、cursor、devin、droid、**dsh**、gemini、grok、hermes、jcode、kimi、kiro、muse、opencode-family、pi-family、zcode）、`state/`、`transcripts/`、`transport/`（`agent-hook-{endpoint-file,endpoint-temp-cleanup,relay,scrub-safe-env,spool,startup,suppression-env,token-check,transport-interference,interrupt-reconciliation}.ts`、`endpoint-publication.ts`、`wsl-hook-relay-contract.ts`）。

### 6.4 hooks 的两条通道与优先级（`src/main/agent-hooks/README.md` 原文要点）

- 「Orca learns what each agent is doing through two channels. Both write into the hook server's status store.」
  1. **Managed integrations**：per-agent hooks / plugins / extensions POST 到 loopback hook server；安装器在 `installation/managed-agent-hook-registry.ts`，每个 agent 的代码在 `src/main/<agent>/`。携带：state、prompt、tool name & input、assistant reply、provider session id（resume 与 native chat 用）、model、subagents。
  2. **OSC 7501**（Program Status Protocol）：agent 把状态写进终端流，Orca 从 PTY 输出读取并应答 `?` 探测。携带：state、blocked `kind`、一行 `msg`、child records。
- 优先级：「hooks win, and OSC 7501 fills in wherever they don't speak」；hooks 在某个状态上静默 2 分钟后由 OSC 接管；规则在 `server/program-status/hook-precedence.ts`。
- 插件工具钩子 `agent.tool.before` / `.after`：只有 Claude Code 的 POSIX 脚本等待决定（`X-Orca-Hook-Decision: claude-pre-tool-use-v1`，最多等 8s，Orca 6s 内应答，打印 `hookSpecificOutput` 的 `deny` / `updatedInput` 或 `{}`）；其他脚本丢弃回复，只观察。DSH 属于「PreToolUse/PostToolUse，reply discarded」一组。
- 「SSH and WSL agents post to a relay on their host, which answers locally and forwards status only, so their tool calls are not hooked yet.」
- OSC 7501 支持矩阵（README 表格）：Claude Code、Grok、pi、oh-my-pi、Codex、Kimi、Kiro、Qoder、Mistral Vibe 会发；**DSH 不发**（表中「Qwen Code, Freebuff, DeepSeek (`dsh`) — source — hooks (qwen-code, dsh)」）。

### 6.5 DSH 的 hook 事件解析（`src/shared/agent-hook-listener/providers/dsh/dsh-events.ts`，已读源码）

- `normalizeDshEvent(state, eventName, promptText, paneKey, hookPayload)`；注释：「DSH's Claude-shaped bridge lacks Notification/PermissionRequest. `ask_user_question` blocks between Pre/PostToolUse; unobservable approval pauses remain working.」
- 事件映射：`UserPromptSubmit` / `PostToolUse` → `working`；`PreToolUse` → `isAskUserQuestionTool(toolName) ? 'waiting' : 'working'`；`SessionStart` → `done` 且 `sessionBoundary: true`（「SessionStart includes create/resume/clear/compact and cannot prove turn completion」）；`Stop` → `done`；`SubagentStart` / `SubagentStop` 只更新子代理表（`MAX_HISTORICAL_CHILD_IDS_PER_PANE = 256`）。
- 子代理：子会话 id 取 `agent_id` ?? `session_id`；子代理事件继承 pane 但保留 lead session 身份（`isDshSubagentProviderSession`）；lead `Stop` 时若后台子代理仍在跑，用 `foldAgentLeadStatus` + `dshChildWorkLiveness` 把 pane 保持为 working，直到最后一个子代理停止（`settleHeldDshLeadStatus`）。

### 6.6 Bot 记忆的 RPC 与夜间整理（已读源码）

- RPC（`src/main/runtime/rpc/methods/bots-memory.ts`）：`bots.memory.forget`（「The one way a fact leaves a bot's MEMORY.md: a turn end puts back any other removal」）、`bots.memory.edit`（Quick add 用 `quickAddBotMemoryChange`，已存在则返回 `alreadyInMemory`）、`bots.memory.history`（`BotMemoryHistoryRow` / `BotMemoryHistoryView`，并发读共享一个 view）、`bots.memory.undo`；全部 `permission: 'workspace'`、`share: 'not-shared'`；作者身份 `BotMemoryAuthor`（owner / owner via cli / bot session / tidy-up）。
- 夜间整理（`src/main/bots/bot-memory-tidy-up.ts`）：「once a night, a bot tidies its own memory from its new chats. Its run has no tools and replies with a draft … which Orca checks and writes itself」。常量：`TIDY_UP_RUN_LIMIT_MS = 10 min`、`TIDY_UP_START_SPREAD_MS = 1 h`（每个 bot 按 id 哈希错峰）、`TIDY_UP_TARGET_FACTS = 60`、`TIDY_UP_MAX_NEW_FACTS = 6`、`TIDY_UP_MAX_FILED = 20`、`TIDY_UP_CHATS = { max: 20, chars: 4000, total: 40000 }`、`TIDY_UP_MEMORY_FILES = { topic: 3000, topics: 12000, archive: 6000 }`、`TIDY_UP_FIRST_LOOKBACK_MS = 24 h`；MEMORY.md 是索引，细节移到 `memory/<topic>.md`，被替换的行进 `memory/archive.md`；回复格式为 `BEGIN MEMORY.md … END`、`BEGIN memory/<topic>.md …`、`BEGIN REPLACED …`；失败码 `tidyUp*`（unfinished / timedOut / couldNotStart / asleep / unreadChats / noDraft / noOps / notListLines / badTopic / tooLong / tooManyRemoved / tooManyAdded / notCopied / tooManyFiled / changed / notApplied）。

### 6.3 Skills

- `src/main/skills/`、`skills/`、`src/cli/skills/guides/`（给 agent 的 CLI 指南，`pnpm generate:bundled-skill-guides` / `verify:bundled-skill-guides`；`orca-cli.md` 有大小上限，罕见任务放 `orca-cli/references/`）；`src/main/mcp-skills/`、`src/main/mcp-servers/`；skill 能力 `SKILL_RUNTIME_CAPABILITIES`。

## 7. 许可证

- GitHub API：`license: { key: "mit", name: "MIT License", spdx_id: "MIT" }`；仓库 public、非 fork、非 archived。README：「Orca is free and open source under the MIT License.」`cloud/README.md`：「The source is covered by the repository's root MIT license.」
- `LICENSE`（仓库根，1070 字节，blob `fbf46fc17dacb1f65e03e2b6290eb53ba94b149d`）原文：

```
MIT License

Copyright (c) 2026 Lovecast Inc.

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

- **移植时必须保留的版权声明**：「MIT License」标题、「Copyright (c) 2026 Lovecast Inc.」、以及 MIT 许可全文（MIT 要求「included in all copies or substantial portions of the Software」）。建议在 sujinn 的 `LICENSE` 之外加 `NOTICE` 或 `THIRD_PARTY_NOTICES.md`，逐文件标注「Ported from stablyai/orca @ 3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c (MIT, © 2026 Lovecast Inc.)」。
- 顶层**没有** `NOTICE`。第三方声明：`docs/site/THIRD_PARTY_NOTICES.md`（5.2 KB）声明 (1) **Geist** 字体（`docs/site/src/assets/fonts/`）— Copyright (c) 2023 Vercel, in collaboration with basement.studio，SIL OFL 1.1；(2) **heic-to / libheif / libde265** — LGPL v3.0，未修改，单独可替换的 renderer chunk，许可文本在 `resources/licenses/heic-to/`（源码树与安装包里都有）。
- `mobile/`、`native/`、`src/packages/*`、`resources/` 的**顶层**已核对（见下两条）；各子目录内部是否另有独立 LICENSE/NOTICE：**未验证**。
- `resources/licenses/`（随源码树与安装包分发）目录：`emojibase-data/`、`github-emoji-names/`、`gitlab-emoji-names/`、`heic-to/`（LGPL-3.0）、`opencc-js/`、`ripgrep/`、`scowl/`、`shadcn/`——移植或再分发时若带上这些资源需保留对应许可文本。
- 已核对**顶层没有**独立 LICENSE/NOTICE 的位置：`mobile/`（顶层只有 `.gitignore`、`.oxlintrc.json`、`Gemfile*`、`README.md`、`app.config.js`、`app.json`、`package.json`、`pnpm-lock.yaml`、`pnpm-workspace.yaml`、`tsconfig*.json`、`vitest.*` 等）、`native/`（顶层只有各子项目目录与 `rust-toolchain.toml`）、`src/packages/process-host/`（`.gitignore`、`README.md`、`package.json`、`scripts/`、`src/`、`tsconfig*.json`、`vitest.config.ts`）。**各子 crate / 子包内部是否另有 LICENSE：未验证**（未逐个下钻）。
- 其他与合规相关的点：Windows 代码签名由 SignPath.io / SignPath Foundation 赞助（README「Signed Builds」，与源码许可无关）；`pnpm-workspace.yaml` 里有大量 `patchedDependencies`（`config/patches/*`）与 `overrides`，移植时若涉及这些依赖需注意补丁本身不随 MIT 之外另行授权（未验证）。

## 8. 移植优先级清单（按价值排序）

| # | 移植内容 | 源文件路径 | 建议 Rust 模块 | 原因 |
| --- | --- | --- | --- | --- |
| 1 | RPC 信封 + 方法注册表 + permission/share 声明 + streaming 方法 | `src/main/runtime/rpc/core.ts`、`dispatcher.ts`、`src/main/runtime/rpc/callers/{rpc-method-permission,rpc-caller-scope}.ts`、`src/shared/rpc-contract/**`（目录树已核对）、`src/main/runtime/rpc/methods/**` | `sujinn-rpc`（`Envelope`, `MethodRegistry`, `Permission`） | server/client 分离的地基；Orca 已把「每个方法必须声明权限」做成注册期强制 |
| 2 | 传输层：Unix socket NDJSON（0600、idle 超时、keepalive、base64 二进制信封）+ WebSocket（同端口静态 Web 客户端、源地址准入、心跳） | `src/main/runtime/rpc/transports/unix-socket-transport.ts`、`transports/websocket/ws-transport.ts`、`node-websocket-lifecycle.ts`、`static-web-client-handler.ts`、`source-admission/*`、`server/runtime-rpc-socket-metadata.ts` | `sujinn-transport`（`unix.rs`, `ws.rs`, `admission.rs`） | 直接对应「部署在服务器上、用户远程调用」；常量与限额可直接照搬 |
| 3 | 配对与认证：pairing offer/QR、device token（SHA-256 + timingSafeEqual）、单次票据交换、E2EE keypair、每请求鉴权 | `src/main/runtime/rpc/server/pairing/**`（`device-registry.ts`、`device-entry.ts`、`device-token-hash.ts`、`pairing-ticket-exchange.ts`、`e2ee-keypair.ts`、`network/pairing-endpoint.ts`）、`server/runtime-rpc-pairing-types.ts`、`server/runtime-rpc-websocket-dispatch.ts`、`server/runtime-rpc-request-admission.ts`、`rpc/mobile/mobile-socket-wiring.ts` | `sujinn-pairing`（`offer.rs`, `device_store.rs`, `ticket.rs`, `e2ee.rs`） | 远程访问的安全边界；「E2EE + device token 取代 TLS」是已验证的取舍 |
| 4 | orcad 式服务端启动：参数、绑定策略、端口回退、stdout 单行就绪 JSON、profile 实例锁、managed stop / idle exit | `src/main/orcad/serve-startup/*`、`src/main/orcad/host-runtime/{orcad-entry,orcad-runtime-rpc}.ts`、`src/main/orcad/instance-lock/*`、`src/main/orcad/host-lifecycle/**`、`src/main/server/serve-readiness.ts`、`src/shared/remote-runtime/orcad-lifecycle/orcad-bind-address.ts`、`serve-supervisor/serve-option-validation.ts` | `sujinn-server`（`cli.rs`, `readiness.rs`, `lock.rs`） | 运维体验（就绪协议、绑定/公网策略、端口回退）可原样复用 |
| 5 | DSH structured chat 适配器：ACP launch spec、权限/审批 patch、会话恢复、转录导入、hooks；底层 JSONL RPC over stdio | `src/main/dsh/*`、`src/main/acp/**`（见 4.7）、`src/main/jsonl-rpc/*`（见 4.6）、`src/main/native-chat/conversation-adoption/structured-agent-cli-conversations.ts`、`src/shared/dsh-session-log.ts`、`src/shared/agent-hook-listener/providers/dsh/dsh-events.ts` | `sujinn-agent-dsh`（`launch.rs`, `permissions.rs`, `transcript.rs`, `hooks.rs`）+ `sujinn-jsonl-rpc` | sujinn 的核心 worker 接入；DSH 是 Orca 一等公民，接口已定型 |
| 6 | 编排：实体模型、Coordinator 循环、Decision gate、access 声明、mutation receipt / replay、能力协商 | `src/main/runtime/rpc/methods/orchestration/**`（`access/*`、`gates/gates.ts`、`messaging/*`、`worker/*`，见 5.6）、`src/main/runtime/orchestration/**`（`coordinator/*`、`db/*`、`crew/*`、`addressing/*`）、`src/shared/orchestration/*`、`src/shared/orchestration-session-workers.ts` | `sujinn-orchestrator`（`run.rs`, `task.rs`, `dispatch.rs`, `worker.rs`, `mail.rs`, `gate.rs`, `coordinator.rs`） | 任务编排是 sujinn 的主功能；幂等与访问控制模型最值得抄 |
| 7 | 终端/会话保活：detached daemon + socket 端点所有权协议 | `src/main/daemon/**`、`src/main/daemon/AGENTS.md`、`native/orca-terminal-host/`（Rust） | `sujinn-pty`（复用 `portable-pty` / 自研 PTY host） | 「会话在服务端保活」的现成答案，且 AGENTS.md 记录了全部竞态坑 |
| 8 | Agent hooks：托管脚本安装、端点凭据文件、状态模型、远程 SFTP 安装 | `src/main/agent-hooks/**`、`src/shared/agent-hook-listener/**`、`src/main/dsh/hook-service.ts` | `sujinn-hooks` | 审批/状态回传通道；与 DSH 适配天然配套 |
| 9 | 记忆：SOUL/MEMORY Markdown 行级规则（类型化行首、owner 保护、围栏感知回填） | `src/shared/bot-soul.ts`、`bot-memory-line-kinds.ts`、`bot-memory-fences.ts`、`bot-memory-anchors.ts`、`bot-memory-lines.ts` | `sujinn-memory`（作为六层记忆里的「可读层」） | 纯函数、确定性、易移植；比整套记忆系统更实用 |
| 10 | worktree：类型、发现结果、创建/删除/归档参数、sparse checkout、setup hooks 信任、跨主机归属 | `src/shared/worktree/types.ts`、`src/shared/worktree/create-types.ts`、`src/shared/rpc-contract/workspaces/worktree-{params,create-params,query-params}.ts`、`src/main/workspace-hooks/*`、`src/shared/worktree/**` | `sujinn-worktree` | 多 worker 并行隔离；Orca 用 sparse checkout + `orca.yaml` setup hooks，**没有** `sharedDirectories` / `.worktreeinclude`（见 5.7） |
| 11 | 协议版本与 capability 协商、staged reply 分片、long-poll 分类配额 | `src/shared/remote-runtime/protocol/protocol-version.ts`、`server/runtime-rpc-staged-replies.ts`、`server/runtime-rpc-long-poll.ts` | `sujinn-rpc`（`caps.rs`, `staged.rs`, `longpoll.rs`） | 版本漂移与大响应的工程细节，成本低收益高 |
| 12 | Relay / 云中转（仅在需要手机外网访问时） | `cloud/packages/relay-contract`、`cloud/apps/relay`、`src/main/runtime/rpc/transports/relay-*.ts` | `sujinn-relay`（可后置） | 依赖云端运维；sujinn 若先走 SSH/Tailscale 可不做 |

## 9. 调研方法与限制

- 未 clone 仓库；只用 GitHub REST API（目录树）与 jsDelivr 镜像（文件原文）按需取。
- 本会话 bash 不可用（workspace-write 无沙箱后端，升级 danger-full-access 被自动拒绝），因此无法本地 grep / 统计行数 / 解码 base64；摘录均为 web_fetch 取回的原文，行号未标注。
- GitHub API 未认证限流 60/h，且出口 IP 共享（103.135.100.151）：调研中途配额耗尽（60/60），15:37 (+08:00) 重置后继续。**已取得的目录树**：仓库根、`src`、`src/main`（完整）、`src/main/{orcad,server,runtime,rpc,rpc/server,rpc/transports,rpc/mobile,rpc/methods,rpc/methods/orchestration,dsh,acp,orchestration,managed-server,ssh,agent-hooks,memory,workspace-hooks,jsonl-rpc,native-chat,bots,hosts,events}`（`src/main/bots` 与 `rpc/methods/orchestration` 中段被截断）、`src/shared`（顶层）及 `src/shared/{worktree,rpc-contract,orchestration,agent-launch,agent-hook-listener}`、`mobile/`、`native/`、`resources/`、`resources/licenses/`、`src/packages/`。**未取得的目录树**：`src/main/{daemon,deepseek,network,phone-account-access,provider-relay,remote-policies,workspaces,git,ipc}`、`src/main/runtime/{client,mobile-cloud-relay,mobile-desktop-relay,terminal,workspaces}`、`src/shared/{remote-runtime,native-chat,agent-session,cli}`、`cloud/` 子树、`src/renderer`、`src/cli`、`src/preload`。
- GitHub code search 需要认证（401），无法做全仓内容检索；因此「`sharedDirectories` / `.worktreeinclude` 是否存在于已读文件之外」标为未验证。
- jsDelivr 对本仓库间歇返回 403（Package size exceeded 50 MB）；备选镜像 raw.githack.com 会跨域重定向到 raw.githubusercontent.com（本环境 503）、cdn.statically.io 不允许 `.ts`。
- 未验证项一律标注「未验证」。
