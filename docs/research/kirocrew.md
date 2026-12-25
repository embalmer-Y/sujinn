# KiroCrew 源码调研报告（server/client 分离视角）

> 调研对象：`github.com/kirodotdev/KiroCrew`（公开仓库，Apache-2.0，Python）。
> 调研方式：GitHub REST API + raw.githubusercontent.com + jsDelivr CDN 按需取文件 + 本地缓存源码（`/tmp/kc/`）。
> 标注约定：读到了源码/文档原文的写"已核实"；只从规格文档转述、没读到源码的写"据规格"；没查到的写 **未验证**。

## 0. 调研基准

| 项 | 值 | 来源 |
|---|---|---|
| 默认分支 | `main` | `GET /repos/kirodotdev/KiroCrew` |
| **main HEAD commit SHA** | **`06b10fdac486116b50dc659533d8f291f7b12937`** | `GET /repos/kirodotdev/KiroCrew/branches/main`（2026-12-25 查询） |
| HEAD 提交时间 / 说明 | 2026-12-25T06:57:52Z；`fix(dashboard): fence tag delete like tag create and rename (#59117)` | 同上 |
| HEAD 的 tree SHA | `5561d993def00b2078e87f2b1baf6d7d06fcf07a` | 同上 |
| 许可证 | Apache License 2.0（`spdx_id: Apache-2.0`） | `GET /repos/kirodotdev/KiroCrew` |
| 主语言 / 体积 | Python；仓库约 8.57 GB（8,570,783 KB） | 同上 |
| 仓库简介 | "A persistent workspace for development work that self-improves and continues beyond one session." | 同上 |
| 主页 | https://kiro.dev/crew/ | 同上 |

说明：

- 本地缓存的文件树 `/tmp/kc-tree.json`（35,225 条）根 tree SHA 是 `2acd8c1e45759078471a96a4c50f67ea97d0e187`，**与当前 HEAD 的 tree SHA 不同**，缓存树落后于当前 main；它对应哪个 commit **未验证**。
- 本报告引用的规格文档与源码均在 2026-12-25 从 `main` 分支按需抓取；HEAD 可能继续前进。
- `/tmp/kc/` 的 15 个缓存文件里有 4 个其实是 503 错误页（`embeddings.py`、`embedding_source_governance.py`、`vector_memory_runtime/recall.py`、`vector_memory_runtime/faiss_index.py`），不能当源码用。

### 0.1 调研过程中的阻碍

- 本会话 **无法执行 bash**：宿主机没有可用的沙箱后端（bubblewrap / Landlock 均不可用），`workspace-write` 沙箱直接拒绝执行；审批弹窗被禁用，无法申请 `danger-full-access`。全部调研只能用 `read` / `glob` / `grep` / `web_fetch` 完成，没有本地脚本能力。
- `raw.githubusercontent.com` 频繁返回 `503 Backend.max_conn reached`（Varnish），并发请求基本全失败，单发约一半成功；`.py` 文件只能走它（jsDelivr 对 `.py` 返回 `application/octet-stream`，抓取工具拒绝）。
- GitHub REST API 未认证限流 60 次/小时，共享出口 IP 很快耗尽；`/tmp/kc-tree.json` 是单行 JSON，`read`/`grep` 只能拿到行首 2000 字符，无法按路径检索。目录定位靠规格文档里的路径引用和少量 API 列举。
- 单次抓取有约 100 KB 上限（超出部分截断），因此 `dashboard-token-auth.md`、`instances.md`、`memory-skills-hooks.md`、`taskrunner.md`、`ws.py`、`server.py` 等大文件只读到前约 100 KB 或首尾。

---

## 1. 仓库结构

总览来自 `docs/architecture/overview.md`（已核实）与 `AGENTS.md`（已核实）。Kiro Crew 的 **gateway 是一个单 asyncio 进程（Python / aiohttp）**，把 CLI、Web dashboard、Electron 桌面、消息渠道多路复用到所选的 ACP harness 上。

| 子系统 | 目录 / 文件 | 说明 |
|---|---|---|
| gateway 服务端 | `src/kiro_crew/dashboard/server.py`（94,634 字节，aiohttp bootstrap，"composed from `dashboard/server_runtime/`"）；`src/kiro_crew/slack/gateway.py` + `slack/gateway_runtime/`（服务组合、退出路径 `exit_path.py`）；`src/kiro_crew/gateway_runtime/service_boot.py` | 没有独立的 `gateway/` 包；"gateway" 是进程整体 |
| dashboard 后端 | `src/kiro_crew/dashboard/`（数百个模块）：`ws.py`、`server.py`、`route_access.py`、`origin.py`、`refresh_tokens.py`、`token_auth*.py`、`handlers/`、`routes/`、`chat_api/`、`messaging_api/`、`server_runtime/`、`handlers_instances*.py`、`session_transfer*.py`、`registry_loopback_*.py`、`relay_*.py`、`slot_ownership.py`、`redaction_audience.py`、`server_response_headers.py`、`server_internal_paths.py` 等 | 路由、WS、鉴权、实例控制面都在这里 |
| dashboard 前端（React SPA） | `website/`（Vite + React 18 + TypeScript + Tailwind + Redux Toolkit + React Query + React Router）；Electron 壳 `website/electron/` | 构建产物暂存到 `src/kiro_crew/static/dist/`，由 Python 后端托管；前端自己的路由文档在 `website/AGENTS.md` |
| CLI | `src/kiro_crew/cli.py`（argparse）、`src/kiro_crew/__main__.py`；仓库根 `cli.sh`（104 KB 安装器）、`install.sh`、`install.ps1`、`cloud-install.sh`、`minimal_install.sh`、`setup.sh`、`make.ps1`、`Makefile` | `kirocrew gateway / service / token / doctor / config / run / tailnet / kas …` |
| channels | `src/kiro_crew/messaging/`（渠道中立契约，`dispatch_admission.py`）、`src/kiro_crew/slack/`、`src/kiro_crew/channel.py`（持久 agent 渠道）、`src/kiro_crew/channel_history.py`、`src/kiro_crew/channel_host/` 与 `kirocrew_channel_slack/`（聊天应用作为渠道 MCP server）；仓库根 `channel-servers/` | Slack、Discord、Telegram、Teams、WeCom、Weixin、Webex、Feishu、iMessage、WhatsApp |
| instances（多实例） | `src/kiro_crew/instances/`：`registry.py`、`port_allocator.py`、`token_mint.py`、`ssm_token_mint.py`、`validation.py`、`run_marker.py`、`ssh_tunnel_manager.py` 及 `ssh_tunnel_manager_{child_text,child,peer,transport,ports,tokens,lifecycle,self_heal,remote_ops}.py`、`diagnostics.py`、`constants.py`、`warm_set.py`、`tunnel_keeper.py`、`remote_update.py`、`crew_ref.py`、`hop_port_guard.py`；控制面 `src/kiro_crew/dashboard/handlers_instances.py` 及 `_gate.py`/`_peer.py`/`_crew_reads.py`；`dashboard/session_transfer*.py`；云端 `src/kiro_crew/cloud/`、`src/kiro_crew/crew_image/`、`src/kiro_crew/managed_env/` | 注册表文件 `~/.kiro/crew/instances.json` |
| sandbox / 安全 | `src/kiro_crew/sandbox.py`（及 `sandbox_*` owner 模块）、`src/kiro_crew/security/`、`src/kiro_crew/hooks.py`、`hook_runtime/`、`src/kiro_crew/platform/`（治理）、`src/kiro_crew/sel.py`（审计链） | OS 层强制点 |
| task runner | `src/kiro_crew/taskrunner.py` + `taskrunner_parts/`（`run_inputs.py`、`run_scope.py`、`workflow_port.py`、`taskq_bridge.py`、`run_registry.py`、`run_reporting.py`、`run_steps.py`、`plan_mode.py`、`run_lifecycle.py`）；`task_models.py`、`task_planner.py`、`task_executor.py`、`task_review_verdict.py`、`task_test_program.py`、`task_reporter.py`、`git_coord.py`、`git_coord_output.py`、`task_status_file.py`、`windows_programs.py`、`taskrunner_log.py`、`taskrunner_switch.py`；状态机 `src/kiro_crew/task.py`；持久队列 `taskq`（`tasks.db`） | 见 §6 |
| memory | `src/kiro_crew/memory.py`（门面）、`memory_schema.py`、`memory_stores.py`、`memory_v2.py`、`memory_index/`、`memory_recall_filters.py`、`memory_record_metadata.py`、`vector_memory.py` + `vector_memory_runtime/`（`recall.py`、`episodic_search.py`、`faiss_index.py`、`embedding.py`、`embedding_repair.py`、`semantic*.py`、`lessons.py`、`lesson_write.py`、`consolidation_relevance.py`、`text_scoring.py`、`retirement.py`、`store_bookkeeping.py`、`term_index.py`、`bulk_ingest.py`、`derived_state.py`、`migration.py`、`write_outcomes.py`、`count_cache.py`）、`vector_memory_constants.py`、`vector_memory_lifecycle.py`、`vector_memory_member.py`、`vector_memory_semantic_write.py`、`vector_memory_inventory.py`、`history.py` + `history_consolidation*.py`、`learn.py`、`context.py` + `context_assembly/`、`embeddings*.py`、`knowledge/`、`member_memory_backup.py`、`memory_startup.py` | 见 §5 |
| 独立 SDK 包 | `packages/crew-sdk`（Crew API 客户端，TypeScript 与 **Rust**）、`packages/crew-ui`、`packages/kirocrew-client-py` | 官方已有 Rust 客户端 |
| 部署 | `docker/`（`Dockerfile`、`compose.yaml`、`seccomp/kirocrew-seccomp.json`）、`packaging/`、`deploy/`、`src/kiro_crew/deploy/skills/`、`src/kiro_crew/crew_image/runtime/`（远端 crew 容器镜像的 Dockerfile） | 见 §4 |
| 文档 | `docs/architecture/`、`docs/system-specs/modules/`（约 100 份模块规格）、`docs/guides/`、`docs/request-for-change/`（RFC）、`docs/reference/crew-api/`（由 OpenAPI 生成） | 规格是"变更控制契约" |
| 根目录 | `LICENSE`、`NOTICE`、`THIRD-PARTY-NOTICES`（约 1 MB）、`AGENTS.md`、`README.md`（268 KB）、`CHANGELOG.md`（490 KB）、`AUTOSDE.yaml` 等 | 见 §7 |

数据目录（`~/.kiro/crew/`，可用 `KIROCREW_HOME` 覆盖）里的关键文件：`config.json`（+ `config.local.json` 覆盖层）、`.env`（渠道令牌、owner id）、`instances.json`、`memory.db` / `memory.faiss` / `memory_index.db`、`memory_stores/<store>/`、`sessions/`（JSONL）、`lessons.jsonl`、`workspace/memory/{preferences.md,projects.md,history/}`、`security_events.jsonl`、`run/gateway-<port>.secret`、`.local_secret`、`models/`（嵌入模型）。

---

## 2. server/client 协议

### 2.1 REST 端点

**路由清单的来源**（已核实）：`.github/route-access-baseline.txt` 列出"还没有标签的路由"（每行 `<METHOD> <path pattern>`，按路径再按方法排序，目测约 900 行，未精确计数）；已打标签的路由在 `src/kiro_crew/dashboard/route_access.py` 的 `ROUTES`（61 KB，**未读**）。标签只是记录，**没有任何请求读它**（`docs/system-specs/modules/route-access.md`，已核实）：

> "The labels are a record. No request reads them, and they do not decide which caller may call a route: each route's own checks do that, unchanged."

主要端点（按域分组，均来自 baseline，另有 `/v1/*` 的若干端点来自规格）：

| 域 | 端点 |
|---|---|
| 认证 / 会话 | `GET /api/auth/me`、`POST /api/auth/refresh`、`POST /api/auth/logout`、`POST /api/auth/mobile-link`（规格：另有 `POST /api/auth/mobile-link/status`）、`GET /api/token/local`、`POST /api/logout`、`POST /api/logout/link`（规格）、`GET /api/sso-login`、`GET /api/sso-ttl` |
| 健康 / 状态 | `GET /api/health`、`GET /api/live`、`GET /api/ready`、`GET /api/status`、`GET /api/version`、`GET /api/system`、`GET /api/debug/gateway`、`POST /api/restart`、`POST /api/restart/when-idle`、`POST /api/shutdown` |
| 聊天 | `POST /api/chat`（不传 `ws=1` 时返回 `text/event-stream`）、`GET /api/stream`、`GET /api/ws`、`GET /api/ws/stt`、`GET /api/ws/terminal/{session_id}`、`GET/POST /api/chat/slots`、`GET/DELETE /api/chat/slots/{slot}`、`POST /api/chat/slots/{slot}/{resume,stop,interrupt,regenerate,rewind,fork,continue,followup,approve,question/answer,steers/{mid}/retract,reset-conversation,…}`、`POST /api/chat/slots/resume-all`、`GET /api/chat/slots/unrestored`、`GET /api/chat/folders`、`GET /api/chat/tags`、`GET /api/chat/threads`、`POST /api/send-message`、`POST /api/delete-message`、`POST /api/update-message` |
| 跨会话控制 | `POST /api/session-control/{create,send,stop,close,read,queue,run-queued,retry,revive,fork,handoff,adopt,broadcast,continue,end-wait,generate-title,reload,release,rename,set-color,set-model,set-note}`、`GET /api/session-control/{crews,history,read,status,summary}` |
| 会话 / crew log | `GET /api/sessions`、`GET/DELETE /api/sessions/{key}`、`GET /api/sessions/{key}/meta`、`GET /api/sessions/search`、`/search/messages`、`GET /api/sessions/health`、`GET /api/sessions/usage`、`GET /api/sessions/{id}/crew-log`、`/crew-log/projection/{name}`、`/crew-log/projections`、`GET /api/crew-log/sessions`、`/units/{unit}/page`、`/units/{unit}/projection/{name}`、`GET /api/crew-sessions/{list,read,search}` |
| 审批 | `GET /api/approvals`、`POST /api/approvals/{id}/{action}` |
| 记忆 | `GET/PUT /api/memory/{preferences,projects,semantic}`、`GET /api/memory/episodic`、`/episodic/search`、`GET /api/memory/recall`、`POST /api/memory/consolidate`、`GET /api/memory/history`、`GET /api/memory/stats`、`GET /api/memory/stores`、`GET /api/memory/embedding-status`、`POST /api/memory/embedding-model`、`GET /api/memory/context-preview`、`GET /api/memory/records`、`/api/memory/provider/*`、`/api/memory/{backup,restore,import,migrate,seed}` |
| Task Runner | `GET/POST /api/taskrunner`、`POST /api/taskrunner/{plan,plan/cancel,refine,from-chat,cancel}`、`POST /api/taskrunner/{task_id}/{execute,retry,pause,to-chat}`、`PUT /api/taskrunner/{task_id}/plan`、`GET /api/taskrunner/{task_id}/{plan.yaml,plan-context}`、`PATCH /api/taskrunner/{task_id}/tasks/{index}`、`PATCH /api/taskrunner/{task_id}/name`、`DELETE /api/taskrunner/{task_id}`；`GET /api/tasks`、`/summary`、`GET /api/tasks/{task_id}`、`/timeline` |
| 实例 | `GET/POST /api/instances`、`GET /api/instances/{search-sessions,versions}`、`GET/PATCH/DELETE /api/instances/{id}`、`POST /api/instances/{id}/{connect,disconnect,restart,refresh-token,embed-token,crew-turn,send-session}`、`GET /api/instances/{id}/{status,capabilities,approval-state,chat-slots,update}`、`* /api/instances/{id}/proxy/{path}` |
| 工作流 / cron | `/api/workflows/{definitions,runs,run,author,…}`、`/api/crons*` |
| 渠道 | `/api/channels*`、`/api/slack/*`、`/api/discord/config`、`/api/telegram/config`、`/api/teams*`、`/api/feishu/config`、`/api/wecom/config`、`/api/weixin/config`、`/api/webex/config`、`/api/imessage/config`、`/api/whatsapp/*` |
| 文件 / 项目 | `/api/file-{read,write,search,grep,raw,download,stream,watch,diff}`、`/api/browse-{dirs,files}`、`/api/upload`、`/api/project/{tree,git/status,git/log,git/branch-diff,session-files,session-file-diff}` |
| 安全 / 审计 | `/api/security/*`、`GET /api/sel/{events,verify,recurring-failures}`、`POST /api/sandbox-doc` |
| MCP / 应用 | `/api/mcp*`、`/api/mcp-gateway/*`、`/api/apps/*`、`/apps/{name}/ui/{path}`、`/apps/{name}/api/{path}`、`/app-frame/{name}/{point}/{point_id}/{frame_id}/{token}`、`* /app-frame-fetch/{name}/{path}` |
| Crew API（`/v1`） | `POST /v1/chat/completions`（冻结）、`POST /v1/responses`、`GET /v1/responses/{id}`、`/input_items`、`POST /v1/responses/{id}/cancel`、`POST /v1/conversations`、`GET /v1/conversations/{id}`、`/items`、`GET /v1/models`、`POST /v1/files`、`DELETE /v1/files/{id}`、`GET /v1/crew/{events,approvals,approvals/{id},capabilities,info,bots,chats}`、`/v1/crew/bots/{bot_id}/{goals,reports,wake}`、`POST /v1/crew/chats`、`POST /v1/crew/chats/{chat_id}/messages`、`GET /v1/crew/chats/{chat_id}/{items,stream}`、`POST /v1/crew/{knowledge/search,memory/recall,notifications}`、`/v1/crew/schedules*`、`/v1/crew/artifacts*`、`/v1/crew/workflows/runs*`、`/v1/crew/owner/{approvals,bots,grant-requests,grants}`、`POST /v1/crew/owner/cards/{card_id}/decision`；OAuth：`GET /.well-known/oauth-authorization-server`、`GET /oauth/authorize`、`POST /oauth/token`、`POST /oauth/revoke` |
| 静态 / SPA | `GET /`、`GET /{name}`（SPA 回退）、`/assets/{tail}`、`/vendor/{tail}`、`/fonts/{tail}`、`/sprites/{tail}`、`/static`、`/logo.png`、`/favicon.ico`、`/app-assets/{tail}`、`/artifact-app/{slug}/{token}/{path}`、`/sandbox-doc/{doc_id}/{token}`、`/apps/{name}/art/{path}`、`/theme/{slug}/assets/{path}`；嵌入页 `GET /embed`、`/embed/sign-in`、`/embed/confirm`、`/embed/approval`、`POST /embed/session`、`POST /embed/sign-in`（规格） |

`/v1` 的契约在 `docs/request-for-change/assets/crew-api/crew-public.yaml` 与 `crew-owner.yaml`（OpenAPI，带 `x-crew-status`、`x-crew-available-to`、`x-crew-not-served-yet` 标记），由 `test/test_crew_api_status_marks.py` 与注册路由对照；参考页由 `scripts/generate_crew_api_reference.py` 生成到 `docs/reference/crew-api/`。

**中间件链**（`src/kiro_crew/dashboard/server_runtime/middleware_chain.py::_install_dashboard_middlewares`，据 `dashboard-token-auth.md`，已核实原文）：由外到内

```
route_latency → card_turn_arrival → contract_refusals → relay_ingress → relay_header_strip
→ deny_audit → app_web_origin → relay_origin → host_canonical_redirect → host_validation
→ reject_compressed_body → no_cache → csrf → token_auth → redaction_audience → sel_audit
→ card_turn_delegation → slot_ownership → spa_fallback → _workflow_ready
→ _crewmate_prune_gate → team_config → _change_card_hook
```

要点：Host 屏障与 CSRF 在 token auth **之前**拒绝错误 `Host` 与跨源写请求；token auth 只做身份；SEL 审计记录已认证操作；`slot_ownership` 决定 app 调用方对 `/api/chat/slots/{slot}/*` 的可达范围（不是鉴权层，无 app claim 的请求原样通过）。

**信任边界与安全分层**（`docs/architecture/security-deep-dive.md`，已核实）：浏览器 ↔ dashboard 的边界由"token auth、CSRF Origin 检查、Host 白名单"三者共同执行；模型输出被当作不可信输入（控制项只看真实的 `tool_input` 命令与解析后的文件路径，不看模型写的展示文本）；操作者可信、agent 不可信（agent 不能放宽自己的天花板）；不假设任何单层有效。分层：Layer 0 OS sandbox（Linux namespace / macOS Seatbelt）→ Layer 1 文件系统门（解析符号链接后的路径）→ Layer 2 命令门（deny 规则、敏感 bash、外泄形状）→ Layer 3 校验（MCP schema、Unicode 归一化、长度上限）→ Layer 4 输出（凭据脱敏 + URL 外泄扫描 + 流式脱敏）→ Layer 5 审计（HMAC 链 SEL）。"Failure is refusal, not degradation"：没有沙箱后端且模式不是 `off` 时 `wrap_argv` 直接抛错而不是无隔离地启动。逐威胁的缓解表（XPIA 凭据窃取、WebSocket 劫持、CSRF、DNS rebinding、未认证远程访问）在 `docs/system-specs/modules/security.md` §Threat Model（**未读**）。

**健康检查**（`docs/guides/docker.md`，已核实）：

> "Liveness probes — `/api/health`, `/api/live`, `/api/ready` are tokenless AND exempt from the DNS-rebinding Host check (orchestrators address containers by IP). Their payloads are secret-free; the build identity fields are additionally stripped unless the caller is direct-local with a served Host."

`GET /api/health` 是 public same-origin；只有 gateway 认为是 direct-local 的调用方才返回 `gateway_id`（32 位小写十六进制），前端用它核对"这个地址是不是我要的那台 Kiro Crew"（`website/src/api/signInGatewayId.ts`）。Host 检查的豁免路径列表是 `dashboard/origin.py` 的 `PROBE_PATHS`（由 `server.py` 导入）；健康处理函数本身所在文件 **未验证**（路由由 `dashboard/routes/register_all` 注册，不在 `server.py` 里）。

**路由守卫 `_guard`**（`src/kiro_crew/dashboard/handlers_instances_gate.py`，据 `instances.md` §6，已核实原文）：

> "All routes are gated by `_guard()`: **deny-by-default**. It rejects a Slack-origin request (an `X-Session-Key` starting `slack:`) with `403`, rejects a request with no `request["user"]` with `401`, rejects any authenticated identity that is not the dashboard owner (`is_owner_dashboard_request`; app tokens included) with `403 owner_only`, and rejects a disabled feature with `403`. Every call, success and denial alike, emits a SEL audit event (`instances_<operation>`)."

`_guard` 源码本身 **未读**。

**静态资源托管**：生产构建产物暂存到 `src/kiro_crew/static/dist/`，由 Python 后端托管（`pip` 安装即带 dashboard）；SPA 壳 `GET /` 与 `GET /{name}` 回退；`MANIFEST.in` 里 `recursive-include src/kiro_crew/static *`（已核实）。静态前缀 `/assets/`、`/static/`、`/fonts/`、`/vendor/`、`/artifact-app/`、`/sandbox-doc/`、`/app-frame/`、`/app-frame-fetch/` 走 token 旁路（§2.3）。

**CSP / CORS / 缓存**（`src/kiro_crew/dashboard/server_response_headers.py`，已核实全文）。除 CSP 外的响应头都是纯数据：

```python
_PERMISSIONS_POLICY = "clipboard-write=(self), clipboard-read=(self)"
_VENDOR_PATH_PREFIX = "/vendor/"
_VENDOR_CORS_HEADER_VALUE = "*"
_PNA_REQUEST_HEADER = "Access-Control-Request-Private-Network"
_PNA_RESPONSE_HEADER = "Access-Control-Allow-Private-Network"
_VENDOR_PREFLIGHT_MAX_AGE_SECS = 7200
_IMMUTABLE_PATH_PREFIXES = ("/assets/",)
_IMMUTABLE_CACHE_CONTROL = "public, max-age=31536000, immutable"
_NO_STORE_CACHE_CONTROL = "no-store, no-cache, must-revalidate, max-age=0"
_WORKER_ASSET_MARKER = "worker"
_WORKER_CACHE_CONTROL = "public, max-age=60, stale-if-error=86400"
```

设计要点：`/vendor/*` 供 sandboxed iframe（null origin、非安全上下文）加载 Tailwind runtime，必须带 `Access-Control-Allow-Origin: *`（内容是公开静态 JS，无凭据）；带内容哈希的 `/assets/` 永久缓存，其余一律 `no-store`；worker chunk 因为 CSP 取自脚本响应头而不能用 `immutable`，改为 60 秒。

**CSP 本体**（`src/kiro_crew/dashboard/server.py`，已核实原文；应用逻辑在 `server_runtime/security_headers.py::_apply_security_headers`）：

```python
_BASE_CSP = (
    "default-src 'self'; "
    "script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval' "
    "https://cdn.tailwindcss.com https://cdn.jsdelivr.net https://cdnjs.cloudflare.com "
    "https://esm.sh; "
    "style-src 'self' 'unsafe-inline' https://cdn.tailwindcss.com https://cdn.jsdelivr.net "
    "https://esm.sh; "
    "img-src 'self' data: blob: https:; "
    "font-src 'self' data: https://esm.sh; "
    "connect-src 'self' ws://localhost:* ws://127.0.0.1:* "
    "https://esm.sh{connect_src_extra}; "
    "media-src 'self' blob:; "
    "worker-src 'self' blob:; "
    "frame-src 'self' blob: https://*.cloudfront.net{frame_src_extra}; "
    "object-src 'none'; base-uri 'self'; form-action 'self'; "
    "frame-ancestors {frame_ancestors}"
)
_LOOPBACK_FRAME_SRC = (
    " http://127.0.0.1:* http://localhost:* http://0.0.0.0:*"
    " https://127.0.0.1:* https://localhost:* https://0.0.0.0:*"
)
_INSTANCES_FRAME_SRC_EXTRA = " http://*.localhost:*"
```

要点（源码注释）：`'wasm-unsafe-eval'` 是给 shiki-wasm 高亮 worker 用的（同源 worker 的 CSP 取自脚本响应头），只允许 WebAssembly 编译、绝不允许 JS eval；`frame-src` 无条件放行 loopback 预览源（Web Preview 面板要框本地 dev server，且 `connect-src` 同步放行是给它的 no-cors 存活探测用），`http://*.localhost:*` 只在 instances 启用时追加；**IPv6 loopback `[::1]` 故意不加**（CSP 语法不接受带方括号主机 + 通配端口的源，Chromium 会整条丢弃）；前端 `website/src/lib/tunnelOrigin.ts::isEmbeddableLoopbackOrigin` 镜像同一集合，两边要同步改。`frame-ancestors` 由 `parent_port_frame_ancestors` / `_embed_parent_port` / `_extra_frame_ancestors` 按 token 的 `embed_parent_port` claim 计算（`instances.md` §17.3）。

同一文件里另一个值得抄的细节：单个请求头上限从 aiohttp 默认 8190 字节抬到 `_MAX_HEADER_FIELD_SIZE = 32 * 1024`——浏览器 cookie 不按端口隔离，127.0.0.1 上每个 gateway 实例的 `mc_token_<port>` / `mc_refresh_<port>` 会堆进同一个 `Cookie` 头，8190 字节大约 16 个端口就超限，请求会在任何 handler 之前被 400 `LineTooLong` 拒掉，连"清理 cookie jar"的请求都执行不了；抬到 32 KiB 让超限请求能进 handler，由 `refresh_tokens.foreign_port_cookies` 过期掉别的端口的 cookie，jar 自我修剪。

**loopback 绑定策略**（`docs/guides/remote-and-mobile.md`，已核实）：

> "The gateway binds `127.0.0.1` and stays there. `is_local_only()` in `dashboard/urls.py` always returns `True` in this build, so **setting `dashboard.url` does not widen the bind**: it only changes the host used in generated links and adds that origin to the CSRF/WebSocket allowlist. The one bind override is `KIROCREW_BIND` (an IP address, validated by `bind_address_for()`), which exists for containers where published ports map to a bridge interface; the official Docker image sets it. Both server paths mount the token-auth middleware unconditionally, so a wider bind never exposes an unauthenticated surface beyond the three token-free liveness probes."

治理策略可以进一步收紧：`bind_address` 列表拒绝未列出的 `KIROCREW_BIND`（回落到 `127.0.0.1`），`dashboard_origins` 列表丢弃未列出的额外 origin。Shared Crew 的 tailnet 直连监听器只绑 Tailscale 地址（`100.x`、`fd7a:`），不与 `KIROCREW_BIND` 并存；SSM 分享用第二个 loopback 端口（`dashboard.shared_crew.ssm_port`，默认 5477），该端口上的连接"永远不是 owner"。

**监听器模型**（`server.py` 启动段 + `server_runtime/listener.py`、`listener_claims.py`，已核实）：主端口绑定成功后依次再起：内部 API 的 **Unix socket site**（仅 POSIX，失败退化为 TCP-only）、**另一个 loopback 族**（`SecondaryLoopback`，防止按名字拨号的客户端被别的进程应答）、tailnet 直连 site（同端口）、SSM site（自己的 loopback 端口）、MCP registry 的 loopback site；然后才写秘密文件 `_write_instance_credentials(secret_path, bound_port, bind_ip, internal_secret, second_loopback.address)`——**按监听器发布凭据，端口 + 绑定地址一起写**（同一端口在另一个地址上是另一方），写完才 arm listener guard 并把每条声明与活着的 socket 对账；全部就绪后 `state.ready = True` 并 `record_boot_to_ready`。`bind_address_for()` 实际定义在 `dashboard/origin.py`（`server.py` 的 import），`is_local_only()` 在 `dashboard/urls.py`。端口回收状态机在 `dashboard/port_reclaim.py`（`BOOTING_PEER` / `FOREIGN_HOLDER` / `HEALTHY_PEER` / `NO_HOLDER` / `RECLAIMED` / `RECLAIM_FAILED`），监听器丢失时以 `listener_guard.LISTENER_LOST_EXIT_CODE` 退出。

**Origin / Host 校验**（据 `instances.md` §3、`docker.md`、`remote-and-mobile.md`，已核实原文）：远端 gateway 接受任意端口上的 iframe，是因为 `check_origin` 信任"等于请求自身 `Host` 的 loopback `Origin`"，`build_allowed_hosts` 只比较主机名，session cookie 按浏览器看到的端口命名（`_cookie_port_from_host`，在 `dashboard/token_auth.py`）；恶意本地页面在任意端口发自己的 `Origin` 而 `Host` 仍是 gateway 的，两者不等会被拒（浏览器不允许脚本伪造这两个头）。手工 `ssh -L 8777:localhost:5476` 这类端口不一致的场景要用 `KIROCREW_ALLOWED_LOOPBACK_PORTS` 显式放行，"CSRF 检查刻意不笼统信任每个 loopback 端口"。对外暴露的推荐形态是前置 TLS 反向代理并把 `dashboard.url` 设成它的 origin；LAN 浏览器在 origin 未放行前仍会被拒。`dashboard/origin.py`（38 KB）**未读**，但从 `server.py` 的 import 可见它导出 `PROBE_PATHS`、`bind_address_for`、`build_allowed_origins`、`check_host`、`check_origin`、`dashboard_socket_path`、`frame_ancestors_value`、`is_proxied_request`、`resolve_dashboard_host`、`should_canonicalize_host`、`AUDIT_CLAIMED_KEY`、`mark_audit_claimed`；对应的中间件在 `server_runtime/security_middleware.py`（`_make_csrf_middleware`、`_make_host_validation_middleware`、`_make_deny_audit_middleware`、`build_host_canonical_redirect`），内部路径分类在 `server_internal_paths.py`（`_CSRF_SAFE_METHODS`、`_MIXED_INTERNAL_API_PATHS`、`_STRICT_INTERNAL_API_PATHS`）。

### 2.2 WebSocket 协议

入口 `GET /api/ws` —— 单条多路复用连接承载所有实时事件（`src/kiro_crew/dashboard/ws.py`，已核实首尾约 100 KB）。处理函数 `_serve_ws` 开头（原文摘录）：

```python
async def _serve_ws(
    request: web.Request, registered: list[web.WebSocketResponse]
) -> web.StreamResponse:
    """GET /api/ws — single multiplexed WebSocket for all real-time events."""
    _check_ws_origin(request)

    from kiro_crew.dashboard.handlers._shared import require_owner_for_dashboard_caller

    # The stream carries every chat's live events and the connect snapshot, which
    # go out by direct send as well as through the hub, so a dashboard session
    # that is neither the owner nor a teammate is refused before the upgrade.
    owner_denied = await require_owner_for_dashboard_caller(request, "ws.connect")
    if owner_denied is not None:
        return owner_denied
    ...
    owner_request = is_owner_dashboard_request(request)
    owner_reader = owner_view_for_request(request)
    ws = LagTolerantWebSocketResponse(heartbeat=30)
    await ws.prepare(request)
```

连接流程（已核实）：origin 检查 → owner/teammate 门禁（升级前拒绝）→ `ws.prepare`（心跳 30 s）→ 预热 GitLab 白名单 → 解析 app token 的事件范围（被禁用的 app 直接 `POLICY_VIOLATION` 关闭）→ `hold_frames(ws)` + `state.register_ws(ws, owner=...)`（hub 暂存帧，保证快照是第一帧）→ 发送连接快照 → 释放暂存帧。

**消息结构**：全部是 JSON 文本帧，服务端→客户端统一信封 `{"type": <事件名>, "data": {...}}`（部分快照帧在信封顶层带附加字段）。

服务端→客户端（已核实）：

| type | 内容 |
|---|---|
| `slots` | 连接快照：全部 slot 列表；dashboard 用户额外带 `folders`、`foldersGeneration`、`tagsGeneration`；顶层还有 `gitlabHostsGeneration`、`governanceGeneration`、`slotsPartial`、`slotsHeldKeys`、`slotsHoldChannels`、`slotsRestoring`、`yolo` |
| `dashboard` | 每 5 s（`_WS_STATUS_INTERVAL`）一次的状态帧：`cached_status_snapshot` + `version`、`platform`、`server_now`；dashboard 用户另带 yolo 授权字段（app socket 不带） |
| `slot_projection/subscribed` | 一次性 revision 下限 `{"revisions": {slot: {fold: revision}}}`，客户端在做任何基线读之前先记下 |
| `members_subscribed` | owner socket 的一次性成员事件日志基线（`lastSeqs`） |
| `browser_live` | 每个聊天的浏览器实时状态快照（仅 owner socket） |
| `subagent_snapshot` / `subagent_done` | 子代理重放帧：`id`、`slot`、`child_session`、`task`、`agent`、`label`、`model`、`requested_model`、`streaming`、`last_tool`、`last_tool_call_id`、`tool_count`、`stalled`、`idle_secs`（仅 stalled 时）、`started`、`batch_id`；完成帧带 `elapsed`、`credits`、`error`、`stopped`、`outcome` |
| `log` | 网关日志环形缓冲重放 `{"type": "log", "data": <parsed line>}` |
| fold hello / `slot_patch` | 客户端在 `?caps=` 声明能力后，hub 用增量 slot 补丁代替整表；未声明则继续收完整 `slots` |

客户端→服务端（已核实，接收循环里的 `msg_type` 分支）：

| type | 作用 |
|---|---|
| `subscribe_logs` | 订阅网关日志并重放环形缓冲；dashboard 用户需 owner，app 需声明 `log` 或 `log:all`（按**当前**有效范围重查，撤销后不能拉历史） |
| `unsubscribe_logs` | 取消 |
| `subscribe_subagents` | 订阅并重放子代理卡片（可带 `slots` 列表；crew-log 关闭时走文件夹回退） |
| `subagent_replay` | 视图显示更多 slot 时按 slot 请求已完成的运行 |
| `unsubscribe_subagents` | 取消 |
| `FRAME_ACTIVITY` | Shared Crew 在线状态（`shared_crew.collab`） |

`ws.py` 里另有 `_handle_slot_focused`（resume 预取）与 `_handle_slot_read`（已读水位）两个处理函数，但接收循环里的分派点在抓取截断处之后，**未验证**。查询参数：`caps=`（能力声明，如 `slot_patch`）、`tab`（标签页标识）。

**slot**：dashboard 的一格聊天就是一个 slot，绑定一个 session；`session_key` 编码来源（`dashboard:<slot>`、`slack:<ts>`、`cron:{id}`、`subagent:{id}`、`taskrunner:<task_id>` 等）。REST 侧 `/api/chat/slots/{slot}/*`；app 调用方的可达范围由 `dashboard/slot_ownership.py` 的 `slot_ownership_middleware` 逐请求判定；已读水位在 `dashboard/slot_read_state.py`。

slot 行（`slots` 帧里的每一行）的字段（`docs/system-specs/modules/session.md`，已核实）：`running`（由 `slot_projection.turn_in_flight` 投影，含关联 session 的 turn lease）与 `interrupted`；turn 在飞时带 `turn`（slot 的单调 `_turn_generation`）与 `turn_gen`（进程内 `chunk_generation()`）、`run_started_ts`、`turn_started_ts`；终结帧 `chat_done` 携带 `turn`/`turn_gen` 与 `run_seconds`，轮中发的 `chat_done`（延迟的 `/compact` 确认）不带这一对（`ends_turn=False`）；slot 详情还带 `has_conversation`（Continue 的守卫答案）。客户端记住每个 slot 最新的已结束 `turn` 对，忽略迟到的重复 `_done`，并拒绝让过期的历史回复把已结束的 turn 恢复成 `running: true`。前端把"第一个报 `running: false` 的行"当作该 slot turn 的结束（`website/src/store/chat/runState.ts`）。

`slot_focused` 是 owner-only 帧，一身三职：(1) 触发 resume 预取；(2) 触发嵌入模型 `keep_warm()`（§5.3）；(3) 驱动"回来时的任务简报"（`dashboard.warm_task_brief`，默认关；离开阈值 `dashboard.warm_task_brief_away_minutes` 默认 30，范围 30–1440）。连接时发的帧带 `announce: true`，不算"回来"，所以重启后的重连波不会触发一轮简报。

**resume / replay**：
- 连接快照（`slots` + 状态 + 投影下限 + `browser_live` + 成员基线）是"重连即恢复"的基础；hub 的广播经 `dashboard/websocket_hub.py` 的 chokepoint 按 socket 过滤（`ws_event_scope.effective_allowed_events`、`filter_slots_for_app`、`strip_owner_only_status`）。
- 子代理卡片双源重放：进程内 `state.subagents` + 持久 crew-log 折叠（`ws_subagent_fold.read_fold_subagent_records`，上限 `PERSISTED_SUBAGENT_REPLAY_KEEP`、`PERSISTED_SUBAGENT_REPLAY_MAX_AGE_SECS`，在专用线程池 `replay_executor()` 上跑，不饿死心跳）；超限会打 `subagent replay truncated` 警告。
- 日志环形缓冲重放。
- `slot_focused` 触发 resume 预取：对"已持久化但未存活"的 session 提前发起 `session/load`，把多秒的 transcript 重放与用户读历史重叠（仅 owner socket）。
- **原生 ACP resume 成功时会抑制重放**（`session.md`，已核实原文）："Successful native ACP resume suppresses replay from both disk and the dashboard's live slot window. … A real cold start uses the canonical merged replay; an explicit reset suppresses that replay instead of silently reloading a fallback. The current request is delivered once and is not replayed as historical input."（包括 cron、恢复与 user-replay 注入；队列排空把精确追加的那一行交给 runner。）
- 批量恢复：`chat_resume_all.collect_interrupted_idle` 用与 slots 投影相同的谓词统计被打断的空闲会话，`is_turn_interrupted` 把结尾的错误行读作"被打断"。
- REST 侧恢复：`POST /api/chat/slots/{slot}/resume`、`POST /api/chat/slots/resume-all`、`GET /api/chat/slots/unrestored`、`POST /api/session-control/revive`；相关模块 `dashboard/restart_resume.py`、`recovery_replays.py`、`session_control_replay.py`（未读）。
- 非 WS 回退：`/api/chat` 的 `text/event-stream`（调用方不传 `ws=1` 时）；另有 `GET /api/stream`。
- 其他 WS：`GET /api/ws/stt`（听写）、`GET /api/ws/terminal/{session_id}`。
- 脱敏：非 owner 的 socket（teammate、pane relay）拿到的帧经 `redaction_audience.for_socket` 脱敏。

### 2.3 认证流程

来源：`docs/system-specs/modules/dashboard-token-auth.md`（已核实前约 100 KB）与 `docs/guides/remote-and-mobile.md`。

**令牌格式**（已核实）：`base64url(payload).base64url(HMAC-SHA256 签名)`，payload 是紧凑 JSON：

```json
{"sub":"U1234ABCD","exp":1711000300.0,"session_exp":1711003600.0,"iat":1711000000.0,"nonce":"…","gen":0,"fam_v":"1","kind":"session"}
```

- `generate_token` 总是发七个 claim：`sub`、`exp`、`session_exp`、`iat`、`nonce`、`gen`（撤销代次）、`fam_v`（凭据族标记）；`app`、`prompt`、`peer_key`、`no_refresh`、`boot`、`require_peer`、`owner_mint`、`family`、`ancestors`、embed 端口等只在设置时加入。
- 两个过期时间：`exp` 是**链接点击有效期**（query 参数校验用它），`session_exp` 是 **cookie 会话有效期**（cookie 校验用它）。
- `kind: "session"` 只出现在作为会话铸造的令牌上；其余 dashboard 用户令牌都是登录链接。
- 签名密钥 `token_signing.key` 持久化；被撤销的 access-cookie nonce 持久化在 `token_revoked_nonces.json`；刷新链对端绑定记录在 `refresh_chains.json`。

三个把会话收得比 `session_exp` 更紧的可选 claim（已核实）：
- `no_refresh`：交换时不发刷新链，并让该端口已有的 refresh cookie 过期，`session_exp` 成为真正的天花板。
- `boot`：会话限定在铸造它的 gateway **进程**（`boot_id.current_boot_id`，每进程值、从不持久化）；链接与 cookie 两条路径都拒绝不匹配，刷新链带着并检查同一 claim，轮转无法越过进程寿命。手机二维码的默认形态（`dashboard.qr_session_until_restart`，默认开）。
- `require_peer`：每个请求（含刷新）都必须经本地 Tailscale daemon 解析成允许的对端身份；只在 `dashboard.qr_session_persist_across_restart` + `qr_session_until_restart` + `dashboard.tailscale.trust_identity` + 非空 `allowed_logins` 同时成立时替代 `boot`。初始 QR URL 是无 claim、5 分钟的注册 bearer，从已验证的允许对端兑换时铸造带该对端 HMAC 签名 `peer_key` 的 access + refresh cookie；daemon 超时或无法归属的转发对端 **fail-closed**，不回落到代理共享的 `ip:127.0.0.1` 身份。普通会话若其 `?token=` 交换解析到了 daemon 验证的允许对端，也会带 `require_peer` + `peer_key` 打开刷新链，并在 `refresh_chains.json`（`chain_peers`）里记第二份权威——从节点 A 偷到的 refresh cookie 在节点 B 重放会被拒（`peer_identity_mismatch`）而不是轮转并把新 access 令牌重新钉到 B。

`owner_mint`（值 `"1"`）标记"为 owner 铸造"的令牌（桌面 `/api/token/local` 引导、启动与 `KIROCREW_READY` 链接、owner 的 Slack 深链、owner 发的 `!dashboard`）；消息白名单用户的链接不带它。它不授予任何权限，只让 owner 门把"曾经的 owner 的会话"标成 `401 stale_session_reauth`。`prompt` claim 把提示词签进 URL（ASCII 转义 JSON），超 3000 字符时丢弃并告警。

**签发**：`kirocrew token [--ttl <n>h|<n>m] [--port] [--bearer]`（CLI），或 Slack `!dashboard` / `/kirocrew dashboard`、Telegram / Webex `/kirocrew dashboard`、Teams `/dashboard`。公开 API（已核实）：

```python
def generate_token(user_id: str, ttl_seconds: int = 3600) -> str: ...
def validate_token(token: str, *, use_session_exp: bool = False) -> tuple[bool, str, str]: ...
    # Returns (valid, user_id, reason)
    # use_session_exp=True for cookie-based access (validates against session_exp)
    # use_session_exp=False for URL click (validates against exp / link window)
def bind_token_peer(token: str, peer_key: str) -> None: ...
def check_token_peer(token: str, peer_key: str) -> tuple[bool, str]: ...
```

**TTL**（已核实）：链接点击窗口 **5 分钟**（"The presigned URL must be opened within 5 minutes"）；会话上限 `MAX_SESSION_TTL_SECS` = **20 小时**（TTL 解析 `<int>h`/`<int>m`，封顶 20h）；刷新链 `MAX_REFRESH_TTL_SECS` 对应 **30 个滑动日**（"silently refreshed for 30 sliding days"）。手机二维码的初始 URL 是"无 claim、5 分钟的注册 bearer"。

**链接→会话交换（CWE-613）**（已核实原文）：

> "The sign-in link token that appears in URLs / Slack DMs / terminal history / access logs is NEVER reused as the long-lived session cookie. On first (query-param) auth the middleware mints a **separate** session token (fresh nonce, same identity, same remaining lifetime) and sets *that* as the cookie. Leaking the link therefore exposes only its 5-minute click window, not the 20-hour session credential."

中间件步骤（已核实）：3. 从 `?token=` 或 `mc_token_{port}` cookie 取令牌；4. 校验签名与过期（query 用链接窗口，cookie 用 `session_exp`；cookie 路径还要求 `kind=session` 或非空 `app` claim，把链接当 cookie 提交会被拒）；5. 检查对端 pin；6. query 首次使用时铸造独立会话令牌、绑定 peer key、把链接自己的 nonce 写入持久化黑名单（链接字符串永远不能再当 cookie）、设置 `mc_token_{port}`（`max_age` 由 `session_exp` 推导）；8. 发布 Shared Crew actor（仅归因）。拒绝时 JSON `code` 为 `forbidden`（链接签名不验时是 `invalid_signature`），带 `X-Auth-Required` 头并写 SEL 行。

**cookie**：
- access：`mc_token_{port}`（端口后缀，按浏览器看到的端口）；refresh：`mc_refresh_{port}`，HttpOnly，路径限定 `/api/auth`，`SameSite=Lax`；`Secure` 只在 `X-Forwarded-Proto: https` 时设置（反代必须转发该头，否则手机浏览器不会把它带上 `wss://` 升级）。
- `no_refresh` 链接与 app token 不发刷新链；带 `prompt` 的令牌上限 3000 字符。

**对端 pin**：默认是客户端地址；Tailscale 路径上是 `ts:node:` / `ts:login:` 身份（`token_auth.TokenStateManager.bind_peer()`）。"普通 loopback 请求也要令牌"（`test_loopback_requires_token`）。

**刷新**：`POST /api/auth/refresh`（按源 IP 限流，桶有硬上限、fail-closed）；`RefreshStateManager` 只允许"链头"重放（同一源 IP、60 s 宽限，用 `platform_compat.deadline_now()` 计时），其他已消费 `jti` 的重放视为令牌复用并撤销整条链；前端 `useRefreshScheduler.ts` 在 `session_exp` 前 1 小时触发，延迟上限 `2**31-1` ms。

**撤销**：`POST /api/auth/logout`（单条 access cookie 及其刷新链）；`kirocrew logout`（推进持久化撤销代次，结束所有会话）；`kirocrew logout --link <url>`（只结束一个**凭据族**，`POST /api/logout/link`，loopback 或同用户 socket + `X-Local-Secret`）；族与祖先在 `family` / `ancestors` claim 里传递，撤销出借方会连带结束子链接。

**手机链接**：`POST /api/auth/mobile-link`（需 access-cookie 会话 + 同源；拒绝未认证与 app 调用方）返回普通签名 URL 令牌 + 可选 PNG data-URI 二维码，`Cache-Control: no-store`，URL 从不写日志；`POST /api/auth/mobile-link/status` 用 `{"token": <link>}` 轮询 `{"redeemed": bool}`（约 52 次 / 5 分钟），只回答同一凭据族。

**旁路清单**（已核实原文）：前缀 `/assets/`、`/static/`、`/fonts/`、`/vendor/`、`/artifact-app/`、`/sandbox-doc/`、`/app-frame/`、`/app-frame-fetch/`（app frame 自带 HMAC 路径令牌或 capability 头，见 `apps/app_frame.py`）；精确路由 `/logo.png`、`/favicon.ico`、`/manifest.json`、`/sw.js`、`/pcm-worklet.js`、`/api/token/local`、`/api/shutdown`、`/api/logout`、`/api/logout/link`、`/api/theme/boot`、`/api/health`、`/api/live`、`/api/ready`；方法限定 `GET/HEAD /apps/<name>/ui/*`、`POST /api/hooks/agent`、`GET /api/hooks/agent/status`、`POST /api/messaging/teams`、`POST /api/apps/<name>/token`、`POST /api/auth/refresh`、`POST /api/auth/logout`、`POST /api/update/revalidate`；四个本地授权路由 `GET /.well-known/oauth-authorization-server`、`GET /oauth/authorize`、`POST /oauth/token`、`POST /oauth/revoke`（`routes/local_authorization.py`，每个 handler 只收 direct loopback 请求）；嵌入页 `GET /embed`、`/embed/sign-in`、`/embed/confirm`、`GET /embed/approval`、`POST /embed/session`。

**内部路由**（已核实）：loopback 调用方带有效 `X-Internal-Secret` 才放行；混合内部路径可校验 cookie；严格内部路径拒绝非 loopback。`GET /api/token/local` 自带三道门（loopback 或同主体 unix 对端、`X-Local-Secret`、本地 owner 进程检查）；`?kind=session` 给无 cookie jar 的客户端（`kirocrew token --bearer`）。

**Crew API bearer**：只在 `/v1/*` 路径读 `Authorization: Bearer`（`/api/*`、WebSocket、冻结的 `POST /v1/chat/completions` 都不读）；bearer 请求不做交换、不设 cookie；首次认证请求时绑定 peer key。

**app token**：交换得到的 session cookie 保留 `app` 与 `app_iat`，**没有刷新链**；可达范围 = app 自己的命名空间 + manifest 的 `permissions.api` 前缀（`token_auth_app_scope.py`）。

**相关文件**：`dashboard/token_auth.py`（中间件与门面）、`token_auth_paths.py`（旁路）、`token_auth_tokens.py`（铸造/校验/pin/撤销）、`token_auth_app_scope.py`、`token_auth_callers.py`、`refresh_tokens.py`（76 KB）、`revocation_gen.py`、`mobile_link_status.py`、`crew_api_auth.py`（`crew_api_bearer`、`OWNER_ONLY_PUBLIC_ROUTES`、`APP_SERVED_ROUTES`）、`crew_api_owner.py`、`crew_api_scopes.py`、`relay_headers.py`、`slot_ownership.py`、`redaction_audience.py`、`apps/app_web_origin.py`、`relay_viewer/browser_origin.py`；前端 `website/src/hooks/useRefreshScheduler.ts`、`website/src/api/refreshOnce.ts`、`website/src/api/readAfterRenewal.ts`、`website/src/api/client.ts`、`website/src/api/signInGatewayId.ts`、`website/src/api/signInCommand.ts`、`website/src/hooks/useLinkRedeemed.ts`。

---

## 3. 远程与多实例

来源：`docs/system-specs/modules/instances.md`（已核实前约 100 KB，§1–§6 与 §5.1–§5.3）。

### 3.1 hub 与远程 crew 的连接模型

> "Lets a single Kiro Crew gateway (the **hub**) manage and switch between several **remote** Kiro Crew instances (dev hosts, EC2, home servers) over SSH **or AWS SSM Session Manager** tunnels, embedding each remote dashboard as an iframe pane below a switcher strip. On by default (`instances.enabled`); `false` turns it off. No tunnel opens until the owner adds a crew and connects it."

关键性质（已核实原文）：默认开启但**不主动联网**；控制面 **owner-only**（未认证 401，其他身份含 app token 一律 `403 owner_only`）；**loopback-only**（`127.0.0.1:<local>` → `127.0.0.1:<remote>`）；**warm 而非持久**（令牌上限 20h，到期前重铸；离开 warm set 的 pane 被丢弃）。

架构（已核实）：

```
hub gateway
  dashboard SPA: InstanceTabBar / InstancesViewport（warm <iframe>: http://<host>:<port>/?token=）
  dashboard/handlers_instances.py  →  instances/ 包
      registry.py          ~/.kiro/crew/instances.json
      port_allocator.py    空闲 loopback 端口探测（base 7778）
      token_mint.py        ssh <host> kirocrew token → JWT（从不记日志）
      validation.py        防注入的 ssh_host / remote_bin 守卫
      run_marker.py        <home>/run/gateway-<port>.bin 启动器提示
      ssh_tunnel_manager   监督 ssh -N -L、探测、自愈、刷新
      diagnostics.py       ssh → 远端 dashboard → 本地转发 的逐级探测
        | ssh -N [-C] -L 127.0.0.1:<local>:127.0.0.1:<remote> <ssh_host>
        v
  远端 gateway（kirocrew gateway 绑 127.0.0.1:<remote_port>，默认 5476）
```

本地转发端口是**分配**的而不是镜像的（`connect()` 从 `PortAllocator` 取空闲端口，不要求等于 `inst.remote_port`），因为所有 stock gateway 都用同一默认端口；端口在 `127.0.0.1` 与 `::1` 上都空闲才算空闲（POSIX 设 `SO_REUSEADDR` 只豁免 `TIME_WAIT`，Windows 设 `SO_EXCLUSIVEADDRUSE`）。

**令牌如何在远端签发**（`token_mint.py`，已核实原文）：

> "Runs `kirocrew token --ttl --port --embed-parent-port` (with `KIROCREW_EMBED_FORWARD_PORT` set to the forward's local port when known) on the remote over SSH (run-marker first, then a bin-candidate ladder) and parses the JWT out of the printed URL. Token is returned in memory only, **never logged**."

SSM 版 `ssm_token_mint.py` 通过 `aws ssm send-command` 走 `cloud.ssm` chokepoint。hub 拿到链接令牌后**自己在本地完成链接→cookie 交换**：一次 `GET /api/status?token=<link>`（关闭重定向，保留 `mc_token_{port}` 的 `Set-Cookie`），`ssh_tunnel_manager_peer.py` 负责。凭证托管在 `ssh_tunnel_manager_tokens.py`（`_store_token`、主动刷新循环、TTL 读取、把凭证借给另一个 pane 的 `mint_embed_token`）；刷新比例 0.8（常量）。`instances.json` 只存连接坐标，**从不写凭据或令牌**。

**调对端路由**（`handlers_instances_peer.py` 与 `ssh_tunnel_manager_peer.py`，据规格）：读已连接对端的 capabilities、approval state、versions、live sessions（chat-slots）并**代理**到对端（`proxy_request`、`peer_capability`、`peer_version`、`search_sessions_remote`、`send_session_bundle`、`token_validates`）；对端身份用 `/api/health` 的 gateway-id 探测（`_peer_identity`、`_peer_gateway_id`）加环路检查。控制面路由（已核实 baseline + 规格 §6）：`GET /api/instances`（列表 + 实时状态 + `warm_set_cap` + `active`）、`POST /api/instances`、`PATCH/DELETE /api/instances/{id}`、`POST .../connect|disconnect|restart|refresh-token|embed-token|crew-turn|send-session`、`GET .../status|capabilities|approval-state|chat-slots|update`、`* /api/instances/{id}/proxy/{path}`、`GET /api/instances/search-sessions`（联邦会话搜索）、`GET /api/instances/versions`。MCP 专用的 crew 范围会话读在 `handlers_instances_crew_reads.py`（§18，**未读**）。会话搬迁在 `dashboard/session_transfer.py`、`session_transfer_install.py`、`session_transfer_intake.py`、`session_transfer_layers.py`、`session_transfer_staging.py`（§14，**未读**）。链式跳（经由另一台 crew 到达）在 `hop_port_guard.py`（§17，**未读**）。

**iframe 嵌入**：`InstancesViewport` 用 `http://<host>:<local_port>/?token=` 的 warm iframe；远端 CSP `frame-ancestors` 只认 `embed_parent_port` claim 指定的端口；pane 的凭证要"命名页面自己的端口"（`lib/paneCredential.ts`，必要时向 `POST /api/instances/{id}/embed-token` 另铸）。feature 关闭时 `/api/instances/*` 返回 `403 {"code": "instances_disabled"}`。桌面端还有 `instances/tunnel_keeper.py`（无本地 gateway 时由 Electron 自己持有转发）。

**配置键**（`instances.*`，已核实）：`enabled`（启动时读）、`warm_set_cap`、`ssh_compression`（默认 true，隧道 argv 加 `-C`）、`connect_timeout_secs` 45、`mint_timeout_secs` 60、`max_recovery_attempts` 8（上限 100）、`recover_backoff_max_secs` 30（上限 300）、`probe_failure_threshold` 3、`tunnel_base_port` 7778、`managed_env_endpoint`。不可配常量：探测间隔 10 s、端到端健康探测超时 4 s、令牌刷新比例 0.8、存量令牌探测超时 2 s。

### 3.2 安全模型

**argv 调用与字符集校验**（`src/kiro_crew/instances/validation.py`，已核实全文）。模块文档说明了两类攻击与防线：选项注入（`-oProxyCommand=…` 被当成选项）与远端 shell 注入（`remote_bin` 被双引号嵌进远端 shell 命令串）。摘录：

```python
# Host charset: letters, digits, dot, hyphen, underscore, and a single optional
# ``user@`` prefix. No whitespace, no shell metacharacters. Length-bounded.
_HOST_SEGMENT_RE = re.compile(r"^[A-Za-z0-9_][A-Za-z0-9._-]*\Z")
_MAX_HOST_LEN = 255

# remote_bin: an absolute or ~/ path to the kirocrew binary. Allows letters,
# digits, dot, underscore, slash, hyphen, tilde, and spaces. Crucially excludes
# ``$`` (no command substitution / var expansion we don't control), quotes,
# and every shell control character. Length-bounded.
_REMOTE_BIN_RE = re.compile(r"^[A-Za-z0-9._/~ -]{1,512}\Z")

_SSM_TARGET_RE = re.compile(r"^(i|mi)-[a-f0-9]{8,17}\Z")
_ECS_TARGET_RE = re.compile(
    r"^ecs:(?P<cluster>[A-Za-z0-9][A-Za-z0-9_-]{0,254})"
    r"_(?P<task>[0-9a-f]{32})"
    r"_(?P<runtime>[0-9a-f]{32}-[0-9]{1,20})\Z"
)
_ASG_RESOLVER_RE = re.compile(r"^asg:(?P<name>[A-Za-z0-9][A-Za-z0-9._-]{0,254})\Z")
_PARAM_RESOLVER_RE = re.compile(r"^param:(?P<name>[A-Za-z0-9_./][A-Za-z0-9_./-]{0,1010})\Z")
_SSM_RUN_AS_RE = re.compile(r"^[a-z_][a-z0-9_-]{0,31}\Z")
_AWS_REGION_RE = re.compile(r"^[a-z]{2}(-gov)?-[a-z]+-[0-9]{1,2}\Z")
```

要点：所有正则用 `\Z` 而不是 `$`（`$` 会匹配尾随换行之前，`"20h\n"` 能过）；用 `[0-9]` 而不是 `\d`（`\d` 匹配 Unicode 数字）；任何以 `-` 开头的段直接拒绝；`validate_ssh_host` / `validate_remote_bin` / `validate_ssm_target` / `validate_ssm_run_as` / `validate_aws_profile` / `validate_aws_region` 在**拼命令行之前**最后一步调用（registry 只做轻量早拒）。`ttl` 用同一正则 `^[1-9][0-9]{0,3}[hm]\Z`；`id` 是 slug `^[a-z0-9][a-z0-9-]{0,62}\Z`。§11 的其余细节未读。

**进程与隧道**：POSIX 上每次 ssh（mint、诊断、隧道）都跑在 `under_group_leader` 下（一个自领进程组的 `/bin/sh`，把 SIGTERM 传给 ssh，ssh 退出后 SIGTERM 自己的组）；一次性 argv 加 `ControlMaster=no`，避免起共享后台连接。孤儿转发器回收只认 manager 自己记录并 HMAC 签名（`forwarder_sig`，密钥派生自 SEL 信任根 `sel_hmac_key_path()`）的身份记录，再核对 pid、进程启动时间、argv 指纹（`/proc/<pid>/cmdline`、`KERN_PROCARGS2`），SIGTERM→SIGKILL 前再验一次启动时间；"绝不做进程表扫描"（曾因按 argv 模式匹配误杀用户自己开的转发）。超时或取消的 mint 会 `kill_and_reap` 掉 ssh 子进程。

**短期令牌与 origin 校验**：远端令牌 20h 封顶、0.8 处主动重铸、只驻内存、从不记日志；`check_origin` 只信任与请求 `Host` 相等的 loopback `Origin`；`frame-ancestors` 绑定 `embed_parent_port`；控制面 owner-only + SEL 审计。

### 3.3 对 Rust server/client 分离的适用性

**适合直接借鉴**：
1. **hub 只做"控制面 + 转发"，数据面走对端自己的会话**：hub 通过 `/api/health` 的 gateway-id 确认对端身份，再把请求代理到对端（`proxy_request`），远端令牌由远端自己签发、hub 只在内存里持有并在 0.8 TTL 处重铸。sujinn 的 server 完全可以照这个模型做"主 Bot 聚合多个 worker"。
2. **远端签发短期令牌 + 链接→会话交换**：链接 5 分钟点击窗口、换成一个独立 nonce 的会话 cookie、链接 nonce 进黑名单——这条对"用户远程调用"很关键（链接会出现在终端历史、聊天记录、访问日志里）。
3. **access + refresh 双 cookie**：refresh 限定路径 `/api/auth`、HttpOnly、链头单次宽限、按源 IP 限流 fail-closed、撤销代次与凭据族。
4. **argv 列表 + 锚定字符集校验**：Rust 侧 `Command::new().args()` 没有 shell，但选项注入（`ssh -oProxyCommand=`）仍然成立；`\Z` vs `$`、`[0-9]` vs `\d` 的教训直接可用。
5. **loopback 绑定 + 前置 TLS 反代 + `dashboard.url` 只改 origin 不改 bind**；`KIROCREW_BIND` 仅给容器用；治理策略可把 bind/origin 收窄。
6. **owner-only 控制面 `_guard` 的 deny-by-default 顺序**（Slack 来源 403 → 无 user 401 → 非 owner 403 → feature 关闭 403 → 每调用写审计）。
7. **健康探针三件套**（`/api/health`、`/api/live`、`/api/ready`）无令牌、免 Host 检查、无秘密；对 direct-local 才回 `gateway_id`。

**不适合照搬**：
1. **iframe 嵌 dashboard**：KiroCrew 的多实例是"把远端整站嵌进 iframe"，为此付出了 CSP `frame-src`/`frame-ancestors` 放行 `*.localhost`、cookie 按端口区分、凭证"命名页面端口"（`embed-token` 另铸）、pane 转发端口管理等一堆复杂度。sujinn 既然是 server/client 分离、单一聊天窗口，应该让**客户端直接连 server**，用服务端聚合远端 worker 的会话（读 transcript / running state / pending approval）而不是嵌整站。
2. **依赖 SSH 隧道 + 端口分配**：hub 侧要求 POSIX + OpenSSH，本地端口分配（7778 起）与孤儿转发器回收（HMAC + pid + argv 指纹）都是 SSH 特有包袱。Rust 版更适合 mTLS / WebSocket 反向连接（worker 主动连 server），保留"远端自签短期令牌"这一条即可。
3. **`X-Session-Key: slack:` 之类来源判断、`X-Internal-Secret` 文件秘密**（`run/gateway-<port>.secret`）：都是进程内多来源共存的产物；Rust 分离后用 mTLS 或 Unix socket 的 `SO_PEERCRED` 更直接。
4. **app token 的"命名空间 + manifest 前缀"范围模型**：对 sujinn 的 Agent CLI worker 来说过重，worker 用 capability 列表更简单。

### 3.4 另一种远端形态：crew 容器（Fargate / MicroVM）与云启动器

来源：`docs/system-specs/modules/cloud.md`（已核实前约 100 KB）。这一节与 §3.1 的"SSH 隧道 + iframe"是**两条不同的路**，对 sujinn 的 server/client 分离更有参考价值。

**crew 容器运行时**（`src/kiro_crew/crew_image/runtime/`，设计文档 `docs/request-for-change/rfc-remote-instance-on-fargate.md`）：远端 crew **就是**一个 Linux 容器镜像，不是"跑着 gateway 的主机"。四个进程、一个任务：

| 进程 | 职责 | 暴露 |
|---|---|---|
| Supervisor | 进程顺序、crew bundle 安装、容器自身配置、恢复阶段、拆除 | 无监听器；是任务的 init |
| Front | 接收一个 turn、剥掉路由前缀、经 loopback 转发 | **唯一监听器，端口 8080** |
| Kiro Crew backend | 会话、对话、transcript、MCP、子代理、skills、记忆 | 仅 loopback（`127.0.0.1`，不可配置） |
| Backup sidecar | 把 transcript、归档段和两个权威文件拷到 S3 | 无监听器；配了桶才起 |

> "Nothing serves a user interface." 启动顺序是正确性要求（7 步）：环境门禁（路径布局、模型凭据、沙箱）并安装 crew bundle → 写容器配置（必须在 bundle 之后、backend 之前）→ 在桶里声明写者所有权（原地提升已提交指针的 incarnation，标为 provisional，CAS 指针 ETag，前任从那一刻起被围栏）→ 从桶恢复两个权威文件（必须在下一步之前完成，否则 backend 的周期 flush 会用空集合覆盖"哪些对话存在"的记录；对象不存在以外的失败一律拒绝启动）→ 启动 front 与 sidecar 并等它们清掉 dumpable 标志 → 启动 backend（`wait_until_ready` = 端口应答 **且** boot secret 文件存在；进程活着不算就绪）→ 给 front 发 go 让它此刻才绑端口，最后放 sidecar。

持久性覆盖 transcript、`sessions/archive/` 下的归档段和两个权威文件（`session_map.json`、`open_slots.json`）；S3 键在 `<SMC_BACKUP_PREFIX>/<SMC_CREW_NAME>/` 下，指针是 `authority_generation.json`，每代 `gen/<id>/` 放权威文件与 `transcript_index.json`（`stem -> sha256`），活的 transcript 是 `data/blob/<sha256>`（create-only，内容相同则收敛）；先传全部 transcript 再传权威文件（索引比它命名的字节新，会让 front 去读一个不存在的对象，把活会话读成"没有历史"）；最后用 ETag 上的 compare-and-swap 提交一个指针对象，外加 incarnation 围栏；索引超过 50,000 条或半个读上限（32 MiB）不发布。镜像基础层 `public.ecr.aws/amazonlinux/amazonlinux:2023` 按 manifest-list digest 钉死，AWS CLI 与 gh 的 release 按 per-arch sha256 钉在 Dockerfile 里；镜像不带 kiro-cli（backend 跑 Kiro Crew 自己的 KAS 引擎）。

**Fargate 没有令牌可铸**（已核实原文）：

> "Nothing mints for a Fargate task: it runs the crew container, whose only listener is a front proxy serving a JSON turn API with the backend loopback-only and every control path authorisation-gated and then 404, so there is no mint route to call and no browser to open."

**SSM 上的令牌交接**（`cloud/ssm_handout.py::mint`，已核实）：在 SSM 主机上跑令牌命令但**不让令牌出现在 Run Command 输出里**——固定的标准库程序在主机 `127.0.0.1:<port>`（取自 `HANDOUT_PORTS`）上监听，每个连接先写一次性秘密 SHA-256 的 `listener_proof`（gateway 读到它之后才发秘密，所以先前占住端口的东西拿不到秘密），只对送来该 SHA-256 的连接（常量时间比较）运行命令，退出码 0 才把令牌写回；打印的命令输出里每个 `?token=` 值和每种裸令牌形状（`eyJ…`，1–4 段）都被替换，最后一行是 `KCHO-HANDOUT {…}` 结果。一个预算覆盖整个 mint（`connect.mint_token` 90 s，Instances 用 `instances.mint_timeout_secs`）；端口忙就换端口，最多 3 次；主机上找不到 Python 时 fail-closed（`no_python`，退出 78）。

**crew bundle**（`kiro_crew/crew_packaging/`，`kirocrew crew-bundle`）：把本地 crew 打包成四项 bundle（`agent.json`、`mcp.json`、`manifest.json`、`skills/`）；`plan` 写出 deny-by-default 评审模板，`build` 只在签名计划选中且内容仍匹配评审时记录的内容时才带上某个 skill 或 MCP server；读不到、扫不了、哈希不了的**拒绝而不是跳过**；入口处拒绝没有"相对描述符 no-follow open"的平台（Windows）。

**云启动器的诚实围栏模型**（已核实原文）：`kirocrew cloud launch|list|status|connect|tunnel|login|logout|stop|start|destroy|iam-policy|iam-boundary|doctor`（`cli_cloud.py`）是"人/安装器动作，绝不是 LLM/MCP 工具"。三层：(1) 不注册为 MCP/LLM 工具；(2) shell `deniedCommands` 同时拦原始 AWS CLI 动词和 `kirocrew cloud` 包装（只读 `list`/`status` 放行）；(3) `run_aws` chokepoint 在 agent session 下只允许精确的只读 `(service, operation)` 白名单。但原文明说：

> "Layers (2) and (3) are *best-effort friction*, not containment: a code-executing agent can obfuscate a shell string, `del os.environ['KIROCREW_SESSION_KEY']` before an in-process call, or — since the **default `agent.sandbox = "auto"` resolves to `standard`, which does NOT hide `~/.aws`** — just run `aws`/boto3 directly. So the load-bearing control is the **least-privilege IAM scope of the operator's own credentials**…"

`run_aws` 本身：固定 argv、无 shell、sandbox 包装、只用 `--profile`（绝不 boto3、绝不裸 key），子进程环境去掉 gateway 的 Python 解释器设置和 gateway 自己的凭据。

**对 sujinn 的启示**：远端 worker 完全可以做成"只有 front 监听、backend 只绑 loopback、无 UI"的容器，用一条 JSON turn API 对话；不需要 SSH、不需要 iframe、不需要为它铸 dashboard 令牌。hub 侧保留"远端自签短期令牌 + 内存持有 + 主动重铸"即可。

---

## 4. 部署

### 4.1 service install（systemd / launchd）

来源：`docs/guides/install.md` §Running as a service、`docs/guides/remote-and-mobile.md` §3（均已核实）。

```bash
kirocrew service install    # systemd on Linux, launchd on macOS
kirocrew service status
kirocrew service uninstall
```

- **Linux**：写系统级单元 `/etc/systemd/system/kirocrew.service` 并 enable（`WantedBy=multi-user.target`）；sudo 只用于 `sudo install`（单元 root-owned 0644）、`sudo systemctl`（daemon-reload / enable / restart）、`sudo loginctl enable-linger`；gateway 以 `User=$USER Group=$(id -gn)` 运行，**绝不 root**（`User=root` 直接拒绝安装；解析顺序 `$SUDO_USER` → `$USER` → `$LOGNAME` → 进程 uid 的属主）。单元内容要点：`StartLimitBurst=3` / `StartLimitIntervalSec=300`、`LimitNOFILE=65536`（1024 会让前端生产构建 EMFILE）、`LimitCORE=0`、`RestartPreventExitStatus=`（另一台 gateway 占同一 data home 时退出 78，只失败一次不重启）、`EnvironmentFile=/etc/kirocrew/kirocrew.env`（改端口/环境不必重装）、`Environment="KIROCREW_SERVICE_MANAGED=1"`（卸载时只删自己装的）。`ExecStart` 指向 `crew-venv-current/bin/kirocrew`，更新后自动跑新版本。安装后检查单元前 2 秒是否存活，不活就 exit 1 并打印 journal 命令。
- **没有 systemd 的主机**（容器 PID 1 不是 systemd、WSL 无 systemd）：`service install` 在写任何东西之前拒绝；改用宿主自己的 supervisor，并设 `KIROCREW_SUPERVISED=1`（loop-stall 预算从桌面默认 25 s 换成托管服务默认 90 s）。
- **linger**：agent runtime 跑在服务账户自己的 user manager 下，需要 linger；`service install` 自己开（已开或无 per-user manager 则跳过），失败时安装仍成功并打印手动命令；卸载不动 linger。
- **SELinux**：kirocrew 在 `$HOME` 下时系统单元可能 `203/EXEC` 起不来；安装前先问已加载策略，**确证起不来就拒绝**并打印可直接粘贴的 per-user 单元。策略允许时写 `SELinuxContext=` 行（否则 gateway 写的缓存带 `system_u` 标签，你自己的 shell 硬链接被拒）。
- **macOS**：写 `~/Library/LaunchAgents/dev.kirocrew.gateway.plist`（per-user LaunchAgent，`RunAtLoad`、`KeepAlive=true`、有限 `ExitTimeOut`），无需 sudo；登录时启动而不是开机启动；显式 `kirocrew stop` 会 unload。
- 其他环境变量用 drop-in（`/etc/systemd/system/kirocrew.service.d/`），能跨重装存活。
- 另有手工单元模板 `docs/guides/assets/kirocrew.service` 与 `docs/guides/assets/setup.sh`（per-user）。`kirocrew restart` 在 supervisor 把它放进独立进程组且 stdin 无终端时原地自重启（同 pid）。
- 实现文件（`kirocrew service` 的代码位置）**未验证**；规格入口是 `docs/system-specs/modules/cli.md#service-management`。

### 4.2 Docker 入口

来源：`docs/guides/docker.md`（已核实全文）。

```bash
docker run -d --name kirocrew \
  -p 127.0.0.1:5476:5476 \
  -v kirocrew-home:/home/kirocrew \
  ghcr.io/kirodotdev/kirocrew:stable
```

- 镜像：`ghcr.io/kirodotdev/kirocrew:{stable,latest,insider,nightly,<version>}`，`linux/amd64` + `linux/arm64`，版本标签永不重指；每个 manifest 带 SLSA provenance（`gh attestation verify`）。镜像只吃构建好的 wheel（`make wheel` → `docker build -f docker/Dockerfile`），用 BuildKit bind mount。
- 容器内跑非 root 的 `kirocrew` 用户（uid 1000），状态全在 `/home/kirocrew` 的 named volume；镜像自带 KAS 引擎（`BUNDLE_KAS=1`，约 370 MB，装在 `/usr/local/share/kirocrew/kas`，root 所有）。
- **凭据从环境搬到 `.env` 600**（已核实原文）：

> "Credential hygiene: on every start the entrypoint moves the channel credentials it finds in the environment into the data home's `.env` file (mode 600) and removes them from the gateway's environment before the gateway starts — so they never sit in the long-lived gateway process's `/proc/<pid>/environ`. Environment values win over previously stored ones…"

- **沙箱探测 fail-closed**（已核实）：首次运行（volume 里没有 `config.json`）entrypoint 探测内层 Linux user-namespace 沙箱（`unshare(CLONE_NEWUSER)` → `unshare(CLONE_NEWNS)` → `mount(MS_REC|MS_PRIVATE)` on `/`）：

| 探测结果 | 环境变量 | 写入 posture | agent 执行 |
|---|---|---|---|
| 沙箱可用 | — | `agent.sandbox="auto"` | namespace 隔离 |
| 无可用后端 | `KIROCREW_ALLOW_UNSANDBOXED=1` | `sandbox_allow_unsandboxed_exec=true` | 允许，容器是唯一边界 |
| 无可用后端 | 未设 | `sandbox=auto`（默认） | **禁用（fail-closed）** |

  仓库自带 `docker/seccomp/kirocrew-seccomp.json`（Docker 默认白名单 + 无条件放行 `unshare`/`clone`/`mount`/`umount2`），比 `seccomp=unconfined` 严格得多；AppArmor 主机还要加 `--security-opt apparmor=unconfined`；Kubernetes 上默认 AppArmor profile 会拒 mount（`mount_denied`）。
- **网络与鉴权面**：`KIROCREW_BIND=0.0.0.0` 只在容器网络命名空间内（`-p 127.0.0.1:5476:5476` 保持 host-local）；API 与 WS 无论绑哪都要有效 dashboard token；四个刻意的豁免：三个存活探针、静态资源、本地引导路由（`/api/token/local`、`/api/shutdown`、`/api/logout`、`/api/update/revalidate`、`/api/relay-viewer/token`，要求同机对端 + 文件秘密）、自鉴权路由（webhook、OAuth 回调、HMAC 令牌文档）。CSRF origin 检查作用于所有状态变更请求（`POST /api/messaging/teams` 与 `/app-frame-fetch/` 除外）；DNS-rebinding Host 屏障作用于除三个探针外的所有请求。
- 首次登录：`docker exec kirocrew kirocrew kas login`；`docker exec kirocrew kirocrew token --ttl 2h` 铸登录链接（链接几分钟过期）。
- 镜像带 `HEALTHCHECK` 打 `/api/health`；编排器可用 `/api/live`、`/api/ready`。
- 配置改动：`docker cp` 拷出改再拷回，注意 `docker cp` 写成 root-owned，要 `chown kirocrew:kirocrew`（uid 1000）。

注意区分两个镜像：上面是**gateway 镜像**（`docker/Dockerfile`，跑完整 gateway + dashboard）；**远端 crew 镜像**是 `src/kiro_crew/crew_image/runtime/`（§3.4，supervisor + front + backend + sidecar，无 UI，只暴露 8080 的 JSON turn API），它的构建上下文由 `MANIFEST.in` 单独白名单打包（`Dockerfile*`、`.dockerignore`、`microvm-ssm-agent.json`、`container/*`、`vendor/.gitkeep`），测试在 `container_tests/` 不随 wheel 分发。

### 4.3 配置

- 主配置 `~/.kiro/crew/config.json`，用户覆盖层 `config.local.json`（`config.local.json` 优先）；`config.json` 是 schema 的完整物化（每个字段都写盘，没有逐键来源记录），所以改默认值要走 `config/superseded_defaults.py` 的 report-only 行（`kirocrew doctor` / `kirocrew config defaults` 展示，`--adopt`/`--keep`）。CLI：`kirocrew config set <key> <value>`、`kirocrew config edit`、`kirocrew doctor`、`kirocrew setup`。
- 环境变量（已核实）：`KIROCREW_HOME`、`KIROCREW_PORT`（默认 5476）、`KIROCREW_BIND`、`KIROCREW_CORS_ORIGINS`、`KIROCREW_ALLOWED_LOOPBACK_PORTS`、`KIROCREW_SUPERVISED`、`KIROCREW_ALLOW_UNSANDBOXED`、`KIROCREW_EMBED_MODEL_URL`、`KIROCREW_EMBED_MODEL_PATH`、`KIROCREW_SKIP_MODEL_DOWNLOAD`、`KIROCREW_VENV`、`KIROCREW_PYTHON_DIR`、`KIROCREW_INSTALL_KAS`、`KIROCREW_MANAGED_PYTHON`、`KIROCREW_ALLOW_SOURCE_BUILDS`、`KIROCREW_BUNDLED_KAS_DIR`、`KIROCREW_BASE_PATH`（仅前端构建期）、`KIROCREW_SSM_TARGET`、`KIROCREW_SSM_REGION`、渠道令牌（`SLACK_BOT_TOKEN` 等）。
- 安装：一条命令 `curl -fsSL https://download.crew.kiro.dev/cli.sh | sh`（预构建 wheel，对**签名 manifest** 校验 sha256，无 checksum-only 回退；pipx 或数据目录旁的托管 venv `~/.kiro/crew-venv`；自带的 uv + python-build-standalone 3.12）；`--channel stable|insider|nightly`、`--version`（最低可钉 0.1.2）。
- 会话/运行时默认值（`overview.md`）：warm pool `session.pool_size` 默认 0、`session.pool_ttl_secs` 1800、空闲回收 `session.timeout_secs` 3600、单轮上限 `agent.chat_turn_timeout_secs` 14400（钳制 300..86400，不可关闭）、工具审批窗口 `agent.tool_approval_timeout_secs` 600、连续 5 次失败熔断、自动压缩 70%。
- 沙箱：`agent.sandbox` 默认 `auto`（Linux user namespaces / macOS Seatbelt），standard 档遮蔽 `~/.gnupg`、`~/.docker`、`~/.azure`、`~/.config/gcloud`、crew vault、桌面 cookie jar，但**故意保留** `~/.aws`、`~/.ssh`、`~/.kube` 可见；`strict` 连这些也遮；`off` 跳过。

---

## 5. 记忆系统

### 5.1 六层

`docs/system-specs/modules/memory-skills-hooks.md` §The six memory layers（已核实原文）：

```
Memory storage layers (not a model-input or token budget)

  Preferences            Projects            Recent history
  (preferences.md)       (projects.md)       (history/{date}.md)
  V1: consolidator-      V1: consolidator-   V1: multi-tier decay
      replaced              replaced        V1 daily files only
  V2: manual anchors    V2: manual anchors
        |                     |                     |
        +---------------------+---------------------+
                              |
    Semantic memory (SQLite key-value)
    pref.* / project.* / user.* keys, confidence-gated writes
                              |
    Episodic memory (past conversation fragments)
    FAISS (or stdlib) vector search + MMR (time decay only in V1)
                              |
    Lessons (learned corrections)
    lesson.* keys at confidence 1.0, user-explicit always wins
```

| 层 | V1 存储 | V2 存储 | 实现文件 |
|---|---|---|---|
| 1 Preferences | `workspace/memory/preferences.md` | 手工 anchor（文件） | `memory.py`（门面）、`history_consolidation*.py`（V1 整合写）、`context.py` / `member_essential_context.py`（注入） |
| 2 Projects | `workspace/memory/projects.md` | 手工 anchor（文件） | 同上 |
| 3 Recent history | `workspace/memory/history/{date}.md` | SQLite（学到的每日历史，无 JSONL 回退） | `history.py`（`HistoryConsolidator`、`read_recent_history`）、`history_consolidation_pass.py` |
| 4 Semantic | SQLite 键值（`pref.*` / `project.*` / `user.*`，置信门控） | 同库 | `vector_memory.py`（`VectorMemoryStore`）、`vector_memory_runtime/semantic*.py`、`semantic_insert.py`、`semantic_scoring_patch.py` |
| 5 Episodic | SQLite 行 + 可选 FAISS（`memory.faiss`） | 同库 | `vector_memory_runtime/episodic_search.py`、`episodic_write.py`、`faiss_index.py`、`embedding.py` |
| 6 Lessons | `lesson.*` 键（置信 1.0）+ 遗留 `lessons.jsonl`（V2 同库、无 JSONL 回退） | 同库 | `learn.py`、`vector_memory_runtime/lessons.py`、`lesson_write.py`、`lesson_candidates.py`、`lesson_validation.py` |

V2 是"一个稳定 `member_id` ↔ 一个稳定 `store_id` ↔ 一个受管 SQLite 库"（`~/.kiro/crew/memory_stores/<store>/`），事实、规则、情节、学到的历史、source span、修订、FTS、嵌入都在那个库里；V2 不可用时**显式失败，不回落 Global V1**。V1 每条记录自动保留最近 20 个已接受快照；V2 不做自动历史裁剪。`memory.py` 是手工文档与学到的历史的门面；`memory_schema.py` 定义表；`vector_memory_member.py` 负责独占创建与严格打开（`create_member_database` / `open_member_database` / `read_member_database_identity`）；`memory_stores.py` 解析路径。

**历史衰减**（`overview.md`，已核实）：`memory.read_recent_history` 默认窗口 14 天，窗口内整天全文注入；窗口边界到第 60 天给摘要（标题 + 第一条 + 其余条数）；61–180 天压成一行标记（日期 + 会话数）；超过 180 天完全不读；heartbeat 清理磁盘上超过 `memory.history_max_days`（默认 365）的文件。

**整合（consolidation）**（规格，已核实部分）：30 条消息触发 prefs/projects，3 小时空闲触发每日历史（`check_idle_sessions()` 每 60 s 心跳）；每次整合上限语义 20 / 情节 10 / 教训 10、单值 2000 字符（`vector_memory_constants.py`）；提示里的 `## Current Semantic Memory` 块上限 65,536 字符，超限时按 `memory.consolidation_selection` 选 `newest`（默认）或 `relevance`（轮转 8 KiB + 教训 8 KiB + 最近 8 KiB + 相关性 + 回填）；V2 在一个 SQLite 事务里发布记录、提案、历史、FTS 投影与 source-span 回执；每次 transcript 派生的持久写都进 `ConversationLog.publication_hold`。

### 5.2 检索管线

`src/kiro_crew/vector_memory_runtime/episodic_search.py`（已核实前 400 行与函数索引；1227 行）。`search_episodic` 的阶梯（模块 docstring 原文）：

> "``search_episodic`` dispatches: member V2 scans and fuses the whole private population; V1 tries the FAISS accelerator, then a cosine scan over the stored vectors (numpy-vectorized from the resident scoring set where it fits), then the LIKE keyword fallback. The relevance gate reads raw cosine before ranking, MMR and the ``limit`` cut."

关键常量与打分（原文摘录）：

```python
_EPISODIC_RELEVANCE_THRESHOLD = 0.55
_EPISODIC_LONG_TEXT_CHARS = 300  # texts longer than this get a relaxed threshold
_EPISODIC_LONG_TEXT_THRESHOLD = 0.42  # relaxed threshold for long entries
_EPISODIC_INSTRUCTED_RELEVANCE_THRESHOLD = 0.515
_EPISODIC_INSTRUCTED_LONG_TEXT_THRESHOLD = 0.375
EPISODIC_BLOCK_TEXT_CHARS = 1500
```

```python
def recall_score(cosine, importance, decay_rate, days_old, *, exp=math.exp):
    return cosine * (0.7 + 0.3 * importance) * exp(-decay_rate * days_old)
```

- **门槛**：准入门看**原始 cosine**（不是衰减后的 score），在排序 / MMR / limit 之前执行；短文本 0.55、长文本（>300 字符）0.42；带 query 指令的查询（Qwen3-Embedding）用 0.515 / 0.375。规格明说这不是调好的值："the relevant and irrelevant cosine distributions OVERLAP, so no threshold separates them"。没有 `cosine_sim` 的候选（关键词回退）不适用该门。
- **衰减**：`memory.decay_rates` 按 tag 配置，默认 `_DEFAULT_DECAY_RATE = 0.03`/天，钳制在 `[0, 10]`（0 = 永不老化）；一行多 tag 时取**最慢**的衰减（最小速率）；`episode_age_days` 算天数。
- **MMR**：`mmr=True`（默认）用 `_text_scoring._mmr_rerank` 从**完整候选池**重排（池上限 `_MMR_MAX_POOL`）；FAISS 层取 `k = min(_MMR_MAX_POOL, ntotal)`（有 tag 过滤时收窄为 `min(max(limit*2, 16), ntotal)`，让饥饿探测落到全量层）；`_MMR_LAMBDA` 与 `_MMR_MAX_POOL` 的数值在 `text_scoring.py`，**未读**。
- **FAISS 层**：索引与 `_faiss_id_map` 在 `_db_lock` 下读；命中用一次 `IN (...)` 批量取行（避免 N+1 与拉回向量 BLOB）；FAISS 命中数不足 `min(limit, k)` 时回落到 SQLite 向量层；`_touch_last_accessed` 去抖更新访问时间。
- **常驻打分集**：`_EpisodicScoringSet`（`ids`、`matrix` float32 预归一化、`tag_sets`、`decay_rates`、`importance`、`created_ts`、`text_lens` + `generation`/`data_version` 有效性令牌），上限 `_EPISODIC_SCORING_MAX_BYTES = 64 MiB`（正好覆盖默认 10,000 行 × 1024 维）；超出则每次调用读全量。语义侧常驻集下限 64 MiB，按**当前可用内存的 1/16** 放大、硬顶 1 GiB（`_semantic_scoring_max_bytes()`，探针读不到时 fail-safe 回落到下限）。`patch_episodic_scoring` 在插入/墓碑时增量维护而不是丢弃重建。
- **回退**：无 query 向量时走 FTS5（`fts5_episodic_search`）/ LIKE 关键词（`max(limit, episodic_max)`），不做 MMR。
- 其他常量（`vector_memory.py`，已核实）：置信门槛 0.8、去重门槛 0.88、情景记忆上限 10,000、默认返回 8、文本长度 10–2000、FAISS 每 100 次写盘、SQL 绑定参数上限 500、注入拒绝审计集合上限 1000。
- 提示注入检测（`vector_memory_constants.py`，已核实）：15 条正则 + 零宽字符（Unicode Default_Ignorable）归一化为 WORD JOINER 的第二套模式 + Tag 字符（U+E0020–E007E）按 ASCII 读音的第三套视图。
- `vector_memory_runtime/recall.py` 与 `faiss_index.py` **未读**（本地缓存是 503 页）。

### 5.3 嵌入模型加载与空闲卸载

`embeddings_settings.py`（642 行，已核实）、`embeddings_llama.py`（1660 行，已核实首 170 行与函数索引）、`embeddings_model.py`（577 行，已核实首 120 行）、RFC `docs/request-for-change/rfc-small-machine-embedding-release.md`（已核实全文）、`docs/guides/install.md` §Embeddings（已核实）。

- **模型**：随附 Qwen3-Embedding-0.6B Q8_0 GGUF（`qwen3-embedding-0.6b.gguf`，约 610 MB），`_MODEL_ID = "qwen3-embedding:0.6b"`，`_DEFAULT_DIM = 1024`，sha256 钉死 `06507c7b42688469c4e7298b0a1e16deff06caf291cf0a5b278c308249c3e439`，最小 1,000,000 字节；首次启动后台 HTTPS 下载到 `~/.kiro/crew/models/`，校验 sha256；缺模型时记忆检索降级为关键词/FTS，模型到位后自动切换、无需重启。镜像/离线：`KIROCREW_EMBED_MODEL_URL`、`KIROCREW_EMBED_MODEL_PATH`。
- **运行时**：vendored llama-cpp-python 0.3.34（`src/kiro_crew/_vendor/llama_cpp/`、`_vendor/llama_cpp_libs/`）进程内运行；`memory.embedding_provider` 只接受 `llama_cpp`（默认）与 `ollama_http`（`memory.ollama_url` / `ollama_model` / `embedding_dim`），旧值 `ollama`/`none` 在加载时被强制成 `llama_cpp`。
- **池化与上下文**：默认 last-token（`_POOLING_TYPE_LAST = 3`；自定义模型可在 id 里带 `@mean`/`@cls`）；`_N_CTX = 2048`、`_N_UBATCH = 128`、`_MAX_EMBED_CHARS = 6_000`；无 KV cache 的编码器架构清单 `_ENCODER_ARCHITECTURES`。
- **查询指令**：只有 Qwen3-Embedding 的查询侧加指令 `Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:<text>`，存储侧保持纯文本。
- **调度**：三个优先级 `PRIORITY_INTERACTIVE = 0`（有人在等）、`PRIORITY_NORMAL = 1`、`PRIORITY_BULK = 2`；`EmbeddingWork`（单调 deadline + 取消事件 + 阶段计时）；队列上限 `_MAX_PENDING_EMBEDS = 8`、交互保留 2、批上限 8；bulk 可被抢占（`_MAX_BULK_PREEMPTS = 3`）；每 256 行检查一次是否被放弃（`stop_if_abandoned`）。
- **线程与占空比**：交互线程默认 4（进程可用 ≥12 核时默认 6；不超过"可用核数 − 1"）；bulk 线程默认 1；bulk 占空比默认 0.2（最小 0.05，积压时 0.5），`bulk_pace_delay` 按占空比让路。
- **加载**：`LlamaCppEmbedder` 在**一条自有的推理线程**上跑模型，惰性加载、按优先级调度（`queue.PriorityQueue` + `heapq`）、空闲卸载；`_caller_may_wait_for_load()` 保证事件循环线程绝不阻塞等加载；`_COLD_LOAD_WAIT_SECS = 30`（冷加载等待）、`_LLM_LOAD_RETRY_SECS = 300`（失败后重试间隔）；可切换到子进程模式（`embedding_child_process_enabled`，nice 10，调用基线 60 s + 每文本 30 s，加载超时 300 s，指数重启 1→300 s）。
- **空闲卸载**（RFC + 代码）：`memory.embedding_idle_evict_secs` 默认 `"auto"`——物理内存 ≤ 16 GiB（`platform_compat.host_total_mib`）为 600 s，否则 3600 s；存了具体数字一律照用，`0` = 永不卸载。evictor 线程 `kc-embed-evict` 轮询（上限 `_EVICT_POLL_MAX_SECS = 60`），`evict_if_idle()` 在 embed 进行中、队列非空、加载中、后台 sweep 两段之间一律拒绝卸载；Linux 上空闲 120 s（`_IDLE_REST_SECS`）先归还权重页（`embeddings_rest.rest_if_idle` / `populate_weight_pages`），卸载后再 `malloc_trim`。实测（RFC）：加载前 VmRSS 48 MB → 加载后 1,568 MB → 卸载后 74 MB；热页缓存 reload 约 1.53 s，冷盘 14.7 s；向量逐字节一致。
- **预热**：`keep_warm()`（默认实现是 `prefetch()`，并重启已加载模型的空闲计时；不阻塞调用方、绝不新建 embedder），触发点：`dashboard/ws.py::_handle_slot_focused`、dashboard chat-send handler、`messaging/dispatch_admission.py` 的 `admit_inbound_callback` / `hold_inbound_callback`（授权预留之后、仅已路由消息）。
- **内存优化细节**：KV clear 改为只清 metadata 不 memset（省 224 MiB 的两次 memset）；长批次按 `n_ubatch` 切片解码（否则 logits 缓冲 1.19 GB → 75 MiB）；`embeddings_blas`（BLAS 安全 ubatch）、`embeddings_preempt`（抢占标志）、`embeddings_prefix`（查询前缀缓存）、`embeddings_gguf`（GGUF 元数据/上下文策略）。
- 其余模块：`embeddings.py`（门面）、`embeddings_download.py`、`embeddings_native.py`（`_load_llama_class`）、`embeddings_ollama.py`、`embedding_source_governance.py`、`embeddings_child.py`、`embeddings_shared.py`、`embeddings_rest.py`（本地缓存中 `embeddings.py` 与 `embedding_source_governance.py` 是 503 页，**未读**）。

### 5.4 哪些值得移植到 Rust

**值得**：
1. **检索阶梯 + 准入门读原始 cosine**：FAISS/向量 → 内存余弦扫描 → FTS5/LIKE 回退；门在排序之前；"分布重叠、门是宽松切分而非调优值"的诚实定位。Rust 可用 `sqlite-vec` 或 `hnsw`/`usearch` 替 FAISS，SQLite FTS5 直接可用。
2. **打分公式** `cosine × (0.7 + 0.3·importance) × exp(−rate·days)` + 按 tag 配衰减率、取最慢者、钳制 `[0,10]`。
3. **MMR 从完整候选池重排**（不先截断到 limit），池有上限。
4. **常驻打分集 + 有效性令牌**（进程内 generation + SQLite `data_version`），超内存上限回落每次读；语义集按可用内存 1/16 缩放、探针失败 fail-safe。
5. **六层分离 + 置信门控 + 注入检测 + 审计**：语义写要过 allow-list / 置信 / 注入 / 保留前缀 / 值大小；拒绝码可审计；注入检测含零宽与 Tag 字符绕过。
6. **嵌入模型的空闲卸载与预热**：小机器 600 s / 其他 3600 s 的 `"auto"`、卸载守卫（embed/sweep/加载中不卸）、"人来了就预热"（focus 帧、消息准入）、冷加载只让首个查询付一次。Rust 用 `llama.cpp` 绑定或 ONNX runtime 时同样适用。
7. **V2 的"一个成员一个库、不可用就显式失败不回落"**，以及"读路径不写"（recall 不碰访问时间、不重建索引）。
8. **整合的幂等回执**（source-span receipt：原始总数、消息数、内容 SHA256）与发布 hold。

**不值得 / 需重做**：
- Python 特有的 `owner` 模块 + `_facade_mirror` 补丁面（一个类的方法散在多个模块里再绑回去）——Rust 用 trait + 模块即可。
- `vector_memory_runtime` 里为 GIL / 线程池做的调度（`mc-membg`、scorer in-flight 门）——Rust 的 async runtime 不需要。
- V1 的 Markdown 文件层与 JSONL 回退：Rust 版直接上 SQLite 单库。
- snowballstemmer 词干缓存、纯 Python 重 stem 的大表扫描——Rust 版用 tantivy 或 FTS5 tokenizer。

---

## 6. Task Runner

来源：`docs/system-specs/modules/taskrunner.md`（已核实前约 100 KB）、`docs/system-specs/modules/task.md`（已核实全文）。

**定位**（原文）：

> "Autonomous task executor that reads a spec file, decomposes it into ordered steps via LLM, and executes each step through ACP sessions with test verification, retries, and progress checkpointing."

> "Supports multiple concurrent tasks, interactive tool approval, per-step session isolation with full memory injection, git-coordinated step commits and reverts, independent review via actual diffs, cycle detection, disk persistence across restarts, activity-aware stall detection, and semaphore-bounded parallel execution to prevent resource exhaustion."

### 6.1 spec 分解

- `task_planner.py`：`decompose()`（LLM 分解）、`parse_tasks()`、`normalize_cross_group_deps()`、`group_parallel_tasks()`、`plan_to_chat_context()`、`update_plan_tasks()`、`auto_name()`；YAML 分解（`decompose_yaml`，审计过的路径）。
- `taskrunner_parts/run_inputs.py`：`workspace_dir` 门、spec 读门（`_read_spec_text` / `_read_spec_prefix`）、live `taskrunner.*` 配置（`_refresh_from_config`、`_clamp_parallel_steps`）。
- **spec 读门**（已核实）：路径先过 `hooks.validate_file_path`（只判名字），实际读取走 `hooks.safe_read_file_bytes_nolink`（拒绝最终组件是符号链接、`st_nlink > 1`、非普通 inode、敏感或越根的真实路径），占位前缀 4000 字符（字节上限 `4 * max_chars`，严格 UTF-8）；整篇读取被拒时抛 `PermissionError` 让运行失败，而不是静默用空前缀。
- 计划模式：`taskrunner_parts/plan_mode.py`（分解、构建/编辑 planned project、saved-definition 启动）；保存的 `format: task-plan` 定义**精确解析 YAML，不再 LLM 分解**；计划经 `plan_to_yaml` / `update_plan_tasks` 往返。
- 未指定 `agent` 的运行继承发起聊天的 agent（`workflow_memory.inherited_step_agent`），resume / retry / restart 保持。

### 6.2 步骤执行

- `task_executor.py`：`execute_task()`、`build_task_prompt()`、`self_review()`、`run_tests()`、`check_context()`；每步一个隔离的 ACP session（带完整记忆注入）。
- `taskrunner_parts/run_steps.py`：组与并行上限、步骤准入与发布、replan、token 预算、run-age 时钟（`_MonotonicAge`）、watchdog。
- **声明式步骤状态**：`status_file`（相对步骤工作目录的 JSON，`"status": "failed"` 让步骤失败；缺失/不可读/越界/超 `STATUS_FILE_MAX_BYTES`/非 JSON 对象同样失败）；回复以完整 `[OPTIONS: ...]` 结尾视为"在问人"，步骤回到 `PENDING`、运行转 `paused`，不跑测试、不重试、不 replan。
- **测试验证**（与执行结果分离的 `VerificationStatus`）：`passed`（命令退出 0，唯一"已验证"）/ `failed`（非 0，含 pytest 收集不到测试、超时）/ `skipped`（`--no-test` 或命令起不来）/ `not_configured`（`taskrunner.test_command` 为空）/ `""`（尚无结论，状态回到 pending/in_progress 时自动清空）。命令只来自 `config.json` 的 `taskrunner.test_command`（argv 列表、无 shell、同一 sandbox spawn），失败日志只保留尾部 2000 字符（`credential_cut.cut_tail`）；`taskrunner.require_verification` 打开时只有 `passed` 才算过。
- **审批门**：`requires_approval` / `force_approval`；有 `on_approval` 回调时向发起面提问，拒绝则暂停项目等待编辑；无回调时 `requires_approval` 只警告继续，`force_approval` fail-closed（运行失败且不允许 replan 绕过）。

### 6.3 重试

- 常量在 `task_models.py`（retry、recovery、replan、总任务数、超时、token 预算、进度文件、session 前缀）；并发运行回退 `_MAX_CONCURRENT_TASKS` 在 `run_lifecycle.py`，并行步骤回退 `_MAX_PARALLEL_TASKS` 在 `run_inputs.py`。
- **逻辑失败与 stall 恢复花不同预算**（已核实原文）：`MAX_RETRIES` 只约束逻辑失败；每次批准的 stall 恢复把循环上限抬高一格（`attempt < MAX_RETRIES + stop_recoveries`），"两次普通失败不能再吃掉后面 stall 需要的预算，三次 stall 也不能拿走后面普通失败需要的重试"；原地重跑的上限是 `STOP_RECOVERY_MAX_RETRIES`（与聊天 slot 的 `_tool_stall_retries`、子代理的 `_stop_recovery_used` 同一个预算）。L3 恢复阶梯（`admission.decide_recovery`）按 unit 计数并在 `cooldown_secs` 后衰减。
- 失败路径：测试 `failed` 走有界重试 + 循环检测（"Possible loop" 通知）；进程死亡有恢复计数；stall 有 watchdog（"Warning: Task may be stalled" → "Watchdog: cancelling stalled task"）。
- **replan**：`_try_replan()`（最多 2 次，"Re-planning (attempt N/2)"），失败步骤保持 `FAILED`，未开始的旧步骤标 `superseded` + `SKIPPED`；已 `failed` 或 `paused` 的运行不 replan。

### 6.4 独立评审

- `task_executor.self_review()` + `task_review_verdict.read_review_verdict()`（`task_review_verdict.py`）：用**实际 diff** 做独立评审；步骤状态有 `Reviewing`；评审被拒走重试。评审会话与步骤会话一样读 `run.execution_context`、用 run 的 agent。**self-review 的具体提示、verdict 解析规则在规格 100 KB 之后，未读**。

### 6.5 检查点与持久化

- `task_reporter.py`：`save_progress()`、`load_checkpoint()`、`load_checkpoint_steps()`、`build_resume_context()`、`format_completion_summary()`；`TASK_PROGRESS.md` 进度文件（状态图标表 `TASK_STATUS_ICONS`：Passed / Failed / Running / Reviewing / Pending / Skipped / Cancelled；`load_checkpoint` 认 `Passed` 或旧的 U+2705）。
- `taskrunner_parts/run_registry.py`：`runs.json` 注册表（有序快照、恢复、崩溃恢复、检查点、状态视图）；`TaskRunner._persist_runs` / `_load_runs`。
- 持久任务存完整记录；incognito / temporary 任务只在内存里（无检查点、无进度文件、无任务历史、无失败教训提取）。
- 重启后：有 taskq 准入且 git 协调的运行由 adoption sweep 从检查点自动恢复（"Resumed after a gateway restart"）；无 worktree 的保持 `paused`（"Run not auto-resumed"）。`begin_shutdown()` 在停 memory / MCP broker / session 之前调用。
- 持久任务队列（`taskq.adapters.runner`，`taskrunner_parts/taskq_bridge.py`）：run 行 `taskrunner:<task_id>`、step 行 `taskrunner:<task_id>:task<N>`；write-before-ack；重跑加 `~N` 后缀；`safe_retry = bool(run.branch_name)`。
- 超时与 stall 用**运行年龄**（`platform_compat.awake_now()`，主机挂起不计时），不是两次墙钟读数。

### 6.6 git 协调

`git_coord.py`（已核实开头）：

> "A task rooted in an existing git repository runs on an isolated branch via `git_coord.py`; a non-git folder runs in place without initializing a repository"

- 已有仓库：`git worktree add` 建隔离工作目录，用户 checkout 不动；分支名 `kirocrew/task/<task_id>`。
- 每步 `add` / `commit` / 失败 `reset`；Windows 传 `-c core.longpaths=true`。
- `git_coord_output.read_until_exit`：git 退出后再排空 5 s（`EXIT_DRAIN_SECS`），防止 post-commit / post-checkout 钩子留后台任务占住管道；最多同时保留 16 个（`MAX_HELD_READS`）。
- 结束：`git_coord.finalize`（运行结束时移除 worktree；有未提交改动则保留并点名）；步骤 `uncommitted_work` 标记。
- 状态响应示例含 `branch_name`、`work_dir`、`replan_count`、`tokens_used`、`task_details[].{verification,attempts}`。**§Git Coordination 的其余小节（Finalize 等）在规格 100 KB 之后，未读**。

### 6.7 API

`GET/POST /api/taskrunner`、`POST /api/taskrunner/{plan,plan/cancel,refine,refine/answer,refine/cancel,from-chat,cancel}`、`POST /api/taskrunner/{task_id}/{execute,retry,pause,to-chat}`、`PUT /api/taskrunner/{task_id}/plan`、`GET /api/taskrunner/{task_id}/{plan.yaml,plan-context}`、`PATCH /api/taskrunner/{task_id}/tasks/{index}`、`PATCH /api/taskrunner/{task_id}/name`、`DELETE /api/taskrunner/{task_id}`；`GET /api/tasks`、`/summary`、`GET /api/tasks/{task_id}`、`/timeline`。开关 `taskrunner.enabled`（Settings > Display > Sidebar），关闭时启动返回 `409 app_disabled`。工作流恢复完成前，变更类请求返回 `503 workflow_initializing`，status 与 cancel 仍可用。

`src/kiro_crew/task.py` 是**另一回事**：`Task` 状态机（`Pending → InProgress → AwaitingApproval → Completed/Failed/Cancelled`），Slack handler 每条消息建一个，CLI prompt 不用它。

---

## 7. 许可证

- **`LICENSE`**（11,357 字节，已核实全文）：Apache License, Version 2.0, January 2004 的标准全文，附录版权行是模板占位 `Copyright [yyyy] [name of copyright owner]`，未填具体名字。
- **`NOTICE`**（7,903 字节，已核实全文）开头：

```
KiroCrew
Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved.

This product includes software developed at
Amazon.com, Inc. (https://www.amazon.com/).

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Portions of this software incorporate third-party components; see
THIRD-PARTY-NOTICES for their respective copyright notices and licenses.
```

  NOTICE 还逐条列出：捆绑字体（OpenDyslexic、Atkinson Hyperlegible，SIL OFL 1.1，位于 `website/public/fonts/`）；macOS computer-use 的背景点击路径参考了 Cua Driver（MIT）、open-codex-computer-use（MIT）、yabai（MIT）的做法，"No third-party code is copied"；shell 命令分类器（`website/src/utils/shellCommandParse.ts`、`src/kiro_crew/tool_call_title_shell_*.py`）**重写了 OpenAI Codex `parse_command.rs`（Apache-2.0）的规则集**，"No Rust source is copied"；browser harness 的 fast loop 改编自 browser-use/jev-ultrafast（MIT）与 jev-flappy-bird（MIT）；桌面版捆绑 FFmpeg 7.1.1（LGPL v2.1+）；Python 包 vendored llama-cpp-python 0.3.34（MIT）与 llama.cpp/ggml 原生库（MIT），Linux 目录还带 libgomp（GPLv3 + GCC Runtime Library Exception 3.1）。
- **`THIRD-PARTY-NOTICES`**（1,009,424 字节）：第三方组件的版权与许可全文，含 "Ported rule sets"、"Bundled Fonts"、"Bundled Programs"、"Vendored Libraries" 各节。
- GitHub API 的 `license` 字段：`key: apache-2.0`、`name: Apache License 2.0`、`spdx_id: Apache-2.0`。

**移植到 sujinn 时需要保留什么**（依据 Apache-2.0 §4）：
1. 分发时给接收方一份 Apache-2.0 许可证副本（§4a）——sujinn 仓库里放 `LICENSE`（或 `LICENSES/Apache-2.0.txt`）。
2. 修改过的文件要带显著声明说明你改了（§4b）——移植并改写的 Rust 文件头注明"Ported from KiroCrew, modified"。
3. 在衍生作品的 Source 形式里保留原作品的所有 copyright、patent、trademark、attribution 声明（§4c）——保留"Copyright Amazon.com, Inc. or its affiliates. All Rights Reserved."与"This product includes software developed at Amazon.com, Inc."。
4. 原作品带 `NOTICE` 文件，衍生作品必须包含其中可读的 attribution 声明（§4d），可放在自己的 NOTICE 文件里。
5. 不授予商标许可（§6）：不要用 "KiroCrew"、"Kiro Crew"、"Cua Driver" 等名称作为 sujinn 的产品名；描述来源可以。
6. 免责声明与责任限制（§7、§8）随许可证一并适用。
7. 若移植了"重写的规则集"（如 shell 命令分类、cursor 曲线、browser 元素表），要把对应第三方许可（Apache-2.0 的 Codex、MIT 的 Cua / jev-ultrafast / yabai / Browser Use）一并列入 sujinn 的第三方声明。
8. **不要**搬运 vendored 的 llama.cpp / llama-cpp-python / libgomp / FFmpeg（MIT / GPLv3+例外 / LGPL）：它们是运行时依赖而非可移植源码；Rust 侧若用同类库，按各自许可单独处理。
9. 仓库根 `AGENTS.md` 提到本仓库是"de-Amazoned 的内部包公开 fork"，有 `internal-content-scan` 检查；移植公开仓库代码即可，不要去找内部版本。

---

## 8. 移植优先级清单

按对 sujinn（Rust、server/client 分离、单一聊天窗口、主 Bot + Agent CLI worker）的价值排序。

| # | 优先级 | 源文件 | 建议的 Rust 模块 | 原因 |
|---|---|---|---|---|
| 1 | P0 | `docs/system-specs/modules/dashboard-token-auth.md`（规格）；`src/kiro_crew/dashboard/token_auth.py`、`token_auth_tokens.py`、`token_auth_paths.py`、`refresh_tokens.py`、`revocation_gen.py`、`mobile_link_status.py` | `sujinn-server/src/auth/{token.rs,middleware.rs,refresh.rs,revoke.rs}` | 用户远程调用必须有认证。链接 5 分钟窗口 → 独立 nonce 会话 cookie（CWE-613）、access+refresh 双 cookie、链头单次宽限、撤销代次与凭据族、按源 IP fail-closed 限流，都是现成的安全设计 |
| 2 | P0 | `src/kiro_crew/dashboard/ws.py`、`websocket_hub.py`、`ws_event_scope.py`、`ws_snapshot_hold.py`、`ws_heartbeat.py`、`ws_subagent_fold.py`、`ws_subagent_send.py`、`slot_ownership.py`、`redaction_audience.py` | `sujinn-server/src/ws/{hub.rs,frames.rs,scope.rs,snapshot.rs}`；`sujinn-proto/src/frames.rs` | 单一聊天窗口的实时通道：统一 `{"type","data"}` 信封、连接快照优先（hold frames）、按 socket 的事件范围与脱敏、子代理卡片双源重放、心跳 30 s |
| 3 | P0 | `src/kiro_crew/dashboard/server.py`、`server_runtime/middleware_chain.py`、`server_response_headers.py`、`origin.py`、`urls.py`（后两者未读） | `sujinn-server/src/http/{router.rs,middleware.rs,headers.rs,origin.rs}` | 中间件链顺序（Host 屏障 → CSRF → 认证 → 审计 → slot 归属）、健康探针三件套、静态资源缓存策略、loopback 绑定与 `dashboard.url` 语义 |
| 4 | P0 | `src/kiro_crew/instances/validation.py`、`token_mint.py`、`ssh_tunnel_manager_peer.py`、`ssh_tunnel_manager_tokens.py`、`dashboard/handlers_instances_gate.py`（未读）、`handlers_instances_peer.py`；规格 `instances.md` §6/§7/§11 | `sujinn-server/src/workers/{registry.rs,credential.rs,proxy.rs,guard.rs}` | 多 worker 聚合的核心：远端自签短期令牌、hub 在内存持有并在 0.8 TTL 重铸、`/api/health` gateway-id 确认对端、argv + 锚定字符集校验、owner-only deny-by-default 守卫 + 审计 |
| 5 | P1 | `src/kiro_crew/vector_memory.py`、`vector_memory_runtime/{episodic_search,semantic,lessons,consolidation_relevance,text_scoring,embedding}.py`、`vector_memory_constants.py`、`memory_schema.py`、`memory_stores.py`、`memory_record_metadata.py` | `sujinn-memory/{store.rs,recall.rs,episodic.rs,semantic.rs,lessons.rs,consolidate.rs}` | 六层记忆 + 检索阶梯 + 准入门 + 衰减 + MMR + 常驻打分集 + 注入检测；SQLite 单一权威库的 schema 与迁移可直接照搬 |
| 6 | P1 | `src/kiro_crew/embeddings_settings.py`、`embeddings_llama.py`、`embeddings_model.py`、`embeddings_rest.py`、`embeddings_preempt.py`；RFC `rfc-small-machine-embedding-release.md` | `sujinn-memory/src/embed/{backend.rs,queue.rs,evict.rs,warm.rs}` | 嵌入模型的优先级队列、空闲卸载守卫、"人来了就预热"、小机器 600 s 策略、查询指令前缀；Rust 版换 llama.cpp 绑定即可 |
| 7 | P1 | `src/kiro_crew/taskrunner.py`、`taskrunner_parts/*`、`task_models.py`、`task_planner.py`、`task_executor.py`、`task_review_verdict.py`、`task_reporter.py`、`git_coord.py`、`task_status_file.py`；规格 `taskrunner.md` | `sujinn-orchestrator/{planner.rs,executor.rs,review.rs,checkpoint.rs,git.rs,queue.rs}` | 任务编排：spec 分解 → 步骤执行 → 测试验证 → 独立评审 → 重试/replan → 检查点 → git worktree 协调；逻辑失败与 stall 恢复分账的预算模型尤其值得抄 |
| 8 | P1 | `src/kiro_crew/history.py`、`history_consolidation*.py`、`learn.py`、`context.py`、`context_assembly/`；规格 `memory-skills-hooks.md` | `sujinn-memory/src/{history.rs,consolidate.rs,context.rs}` | 整合触发（30 条 / 3 小时空闲）、提示块上限与选行策略、source-span 回执、发布 hold、历史多级衰减 |
| 9 | P2 | `docker/Dockerfile`、`docker/compose.yaml`、`docker/seccomp/kirocrew-seccomp.json`、entrypoint（文件未读，行为见 `docs/guides/docker.md`）；`kirocrew service install`（实现未读，行为见 install 指南） | `deploy/{Dockerfile,entrypoint.sh,compose.yaml,kirocrew.service}` | 凭据从环境搬到 `.env` 600 并从 gateway 环境移除；沙箱探测 fail-closed；探针免令牌免 Host 检查；systemd 单元细节（`LimitNOFILE`、`LimitCORE=0`、非 root、linger） |
| 9b | P2 | `src/kiro_crew/crew_image/runtime/`（supervisor / front / backend / sidecar）、`src/kiro_crew/crew_packaging/`、`src/kiro_crew/cloud/ssm_handout.py`；规格 `cloud.md` | `sujinn-worker/{Dockerfile,supervisor,front,backup}`、`sujinn-server/src/workers/handout.rs` | "远端 worker 就是一个只暴露 front 的容器"的现成设计：backend 只绑 loopback、启动顺序与就绪判据（端口 + boot secret 文件）、权威文件先恢复后启动、令牌交接不落日志 |
| 10 | P2 | `src/kiro_crew/sandbox.py`、`security/`、`hooks.py`、`platform/governance.py`、`sel.py`；`docs/architecture/security-deep-dive.md`（未读） | `sujinn-server/src/{sandbox.rs,policy.rs,audit.rs}` | Agent CLI worker 的 OS 层隔离与治理天花板（POLICY ∩ PROFILE）、deny 规则、凭据脱敏、哈希链审计 |
| 11 | P2 | `src/kiro_crew/messaging/dispatch_admission.py`、`messaging/`、`slack/`、`channel_host/` | `sujinn-server/src/channels/` | 渠道中立契约（审批、流式、轮中队列、协作取消）与统一准入点；sujinn 若只做单一聊天窗口可先跳过 |
| 12 | P3 | `packages/crew-sdk`（含 Rust 客户端）、`docs/request-for-change/assets/crew-api/*.yaml`、`docs/reference/crew-api/` | `sujinn-sdk/`（Rust）、`sujinn-proto/openapi.yaml` | 官方已有 Rust 客户端与 OpenAPI 契约，定义 server/client 接口时可作参照（不要照抄 `/v1` 的 OpenAI 兼容层，除非需要） |
| 13 | P3 | `src/kiro_crew/dashboard/session_transfer*.py`、`instances/hop_port_guard.py`、`instances/ssh_tunnel_manager_ports.py` | — | 会话搬迁、链式跳、端口回收：只在 sujinn 真要做"会话在 worker 间搬迁"时再看 |

---

## 9. 未验证 / 待补

| 项 | 状态 |
|---|---|
| `dashboard/server.py`（应用工厂与启动段、`_BASE_CSP`、监听器顺序） | 已读（首尾约 100 KB）；健康处理函数、路由注册表在 `dashboard/routes/` 与 `server_runtime/` 各 owner 里，未逐个读 |
| `dashboard/origin.py`（`check_origin` / `check_host` / `bind_address_for` / `build_allowed_origins` / `frame_ancestors_value`） | **未读**（导出名已从 `server.py` import 确认，行为据规格与指南） |
| `dashboard/urls.py`（`is_local_only`） | **未读**（行为据 `remote-and-mobile.md`） |
| `dashboard/server_runtime/security_headers.py`、`security_middleware.py`、`static_assets.py`、`listener.py`、`listener_claims.py` | **未读**（导出名已从 `server.py` import 确认） |
| `dashboard/token_auth*.py`、`refresh_tokens.py` 源码 | **未读**（机制据规格） |
| `dashboard/handlers_instances_gate.py` 的 `_guard` 源码 | **未读**（行为据规格 §6） |
| `instances.md` §7 Security model、§11 Input validation 余下部分、§13 SSM、§14 Session transfer、§15 Federated search、§17 Chaining、§18 Crew-scoped reads | 规格在 100 KB 处截断，**未读** |
| `docs/system-specs/modules/security.md` §Threat Model（XPIA、WebSocket 劫持、CSRF、DNS rebinding、未认证远程访问的逐项缓解） | **未读**（1.7 MB） |
| `dashboard-token-auth.md` 100 KB 之后（bearer 分支细节、Shared Crew、relay 路径等） | **未读** |
| `memory-skills-hooks.md` 100 KB 之后（Semantic / Episodic / Lessons / Embeddings / Skills / Hooks 各节） | **未读** |
| `taskrunner.md` 100 KB 之后（Self-Review 细节、Git Coordination 余下小节） | **未读** |
| `vector_memory_runtime/recall.py`、`faiss_index.py`、`text_scoring.py`（`_MMR_LAMBDA`、`_MMR_MAX_POOL`） | **未读** |
| `embeddings.py`、`embedding_source_governance.py`、`embeddings_download.py`、`embeddings_gguf.py`、`embeddings_native.py`、`embeddings_ollama.py` | 仅 `embeddings_settings.py`、`embeddings_llama.py`（首 170 行 + 函数索引）、`embeddings_model.py`（首 120 行）已读 |
| `route_access.py` 的 `ROUTES`（已打标签的路由） | **未读**；路由清单以 baseline 为准 |
| `kirocrew service install` 的实现文件、Docker entrypoint 脚本文件 | **未读**（行为据指南） |
| CLI 命令全集（`docs/system-specs/modules/cli.md`，608 KB） | **未读** |
| 缓存树 `/tmp/kc-tree.json` 对应的 commit | **未验证** |
| `src/kiro_crew/` 顶层完整文件清单 | API 限流后无法列举；只有规格与文档里出现的路径 |
