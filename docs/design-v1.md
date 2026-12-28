# sujinn 设计文档 v1（Rust，server/client 分离）

> **已被 [design-v2.md](design-v2.md) 取代（2026-12-28）**：产品方向改为 Android 手机 App，服务端跑在手机里，只暴露一个主 Bot；本文保留为 v1 的历史实现与调研记录。
>
> 修订记录
> - 2026-12-25 初稿：Node 单进程 + 内嵌聊天页。
> - 2026-12-25 修订：改用 Rust；server/client 分离与服务器部署；明确复用 Orca 与 KiroCrew 的范围和标注方式；DSH 接入改为 ACP。
>
> 状态：待确认。确认后按 §16 的里程碑实现。
> 工作目录 `/root/project/sujinn`，产品名暂用 sujinn。

## 1. 已确认的决定

| 项 | 决定 |
|---|---|
| 形态 | 本地或服务器上的常驻服务 `sujinnd` + 瘦客户端（浏览器、命令行） |
| 主 Bot | 一个 Agent CLI 会话 + MCP 编排工具 |
| 自主度 | 可配置（auto / plan / step 三档）+ 预算上限 |
| Bot 后端 | v1 只做 DeepSeek Harness；WorkBuddy 桌面端 v2 再接 |
| 任务管理 | 中等：spec 落盘 + 有依赖的任务清单 + 看板 + 暂停/恢复 |
| 记忆 | 完整六层（KiroCrew 式），含向量检索 |
| 语言 | 服务端、命令行、MCP、适配器全部用 Rust；Web 客户端用 TypeScript + React（Vite），类型由 `ts-rs` 生成 |
| 用户模型 | v1 单用户（owner）+ 配对；数据表预留 `user_id`，v2 再加多用户 |
| 远程接入 | 内网或 Tailscale 优先；TLS 和 SSH 隧道作为备选 |
| Lead 权限 | 只读；所有写操作交给 worker |
| 复用 | 能移植的 Orca / KiroCrew 实现直接移植，并在项目里逐文件标注来源 |
| 交付顺序 | 先设计文档，确认后写代码 |

## 2. 调研结论

### 2.1 Orca 的 server/client 架构

已核对源码或文档的：

- **服务端与客户端分离**。服务端保存项目、worktree、终端、账号和 agent 会话；桌面端、浏览器、手机都是客户端。远程模式有 SSH 主机、Remote Orca Server（`orca serve`）、按工作区启动的云主机三种。
- **同一套 RPC，多种传输**。本地走 Unix socket 或命名管道，远程和手机走 WebSocket。订阅与退订成对出现，带 `subscriptionId`。
- **协议版本与能力协商**。`RUNTIME_PROTOCOL_VERSION = 3`，最低兼容客户端和服务端都是 2。只做加法变更：可选字段、新方法、可忽略事件；删除方法、必填参数、字段语义、帧格式、认证变化才升版本。客户端和服务端双向检查，过旧就拒绝并提示升级。
- **配对**。`pairing.createOffer` 生成配对链接和二维码。`pairing.exchangeTicket` 让客户端自己生成设备令牌去换配对令牌；服务端在客户端首次用新令牌登录之前仍接受旧链接，失败不会让已保存的链接失效。Web 客户端把配对信息放在 URL fragment 里，避免进入日志。
- **连接存活**。ping/pong 检测，半开连接直接断开重连。服务端空闲停止有专用关闭码，未决请求按"可能已执行"失败。
- **Agent CLI 走 ACP**。DSH 的启动规格在 `src/main/dsh/dsh-acp-launch-spec.ts`：每次启动写一个 Cordis `--patch` 插件，注入系统提示、沙箱策略和审批策略，禁用 DSH 自带的 permission 插件；MCP 的 stdio 命令必须是绝对路径。
- **worktree-native**。每个任务一个 git worktree，详见 §10.1。

子代理调研、我尚未复核的：服务端进程叫 `orcad`；默认端口 6768，默认绑 127.0.0.1；不用 TLS，改用 X25519 应用层端到端加密加每设备令牌（因为手机端无法固定自签证书）；启动时在 stdout 打印一行 `orca_server_ready` JSON 作为就绪信号。这些细节在实现前要再核对。

### 2.2 KiroCrew 的 gateway 架构

- **gateway + SPA**。gateway 是服务端（默认端口 5476），dashboard 是 React 单页应用，走 REST 和 WebSocket。
- **认证**。每个请求都要 dashboard token（cookie 或签发链接，JWT），默认 1 小时，上限 20 小时；签发链接 5 分钟内有效。`/api/health`、`/api/live`、`/api/ready` 和静态资源免认证。
- **绑定**。gateway 在容器外只绑 loopback；容器内绑 `0.0.0.0` 但靠端口映射控制暴露。
- **远程**。SSH 隧道或 HTTPS 隧道。多实例用 `ssh -N -L` 加 iframe 代理远程 gateway，这个做法不适合我们。
- **部署**。`service install` 注册 systemd 或 launchd；Docker 镜像多架构；启动时把渠道凭据从环境变量移进权限 600 的 `.env` 并从进程环境里删掉；沙箱不可用时默认关闭 agent 执行，除非显式允许。
- **记忆与 Task Runner**。见 §11.1 和 §9。

### 2.3 DSH 的 ACP 接入

本机 `dsh --profile acp` 可用，它是 ACP v1 的 stdio 服务器：

| 调用 | 作用 |
|---|---|
| `initialize` | 公布 `session/list`、`session/resume`、`session/close` 和 Streamable HTTP MCP 支持 |
| `session/new` | 绝对工作目录加 stdio 或 HTTP 的 MCP 服务器声明；返回模型和推理强度的配置项 |
| `session/list` `session/resume` `session/close` | 持久会话跨进程重启后仍可列出、恢复、关闭 |
| `session/set_config_option` | 切换 `model` 或 `reasoning_effort` |
| `session/prompt` `session/cancel` | 每个会话一次一个提示词；可取消 |
| `session/update` | 已提交的 assistant 消息、思考、工具生命周期、配置变化、上下文用量 |
| `session/request_permission` | 权限请求，客户端可以自动回答 |

限制：没有 `session/load`、删除、fork、附加目录、elicitation、终端和计划；只有一个主工作目录。

这比 `dsh --profile headless --json` 一次性运行更适合：会话能持久化，模型可按 Bot 选，权限请求能转给用户，MCP 服务器按会话声明，不需要改用户的 profile 文件。

### 2.4 许可证与可复用性

| 项目 | 许可 | 版权声明 | 移植要求 |
|---|---|---|---|
| Orca | MIT | Copyright (c) 2026 Lovecast Inc. | 保留版权声明和许可全文 |
| KiroCrew | Apache-2.0 | Copyright Amazon.com, Inc. or its affiliates. | 保留许可全文和 NOTICE，说明改动；派生文件仍按 Apache-2.0 |

两个项目都可以移植。KiroCrew 的 NOTICE 里列了它打包的第三方组件（llama.cpp、字体等），我们不打包这些，就不涉及。

### 2.5 本机验证

- Rust 1.101.0 和 gcc 13.3 已安装，crates.io 走 rsproxy 镜像。验证项目 43 秒编过。
- 已确认可用的 crate：tokio 1.55、axum 0.8.9、rusqlite 0.44（bundled，FTS5 可用）、jieba-rs 0.12.1、rmcp 3.17.0、agent-client-protocol 5.10.0、reqwest（rustls）。
- jieba 的 `cut` 会把"记忆系统"切成一个词，精确匹配查不到"记忆"。索引和查询都要用 `cut_for_search`。
- `dsh --profile headless` 缺 `DEEPSEEK_API_KEY`；`dsh --profile acp --help` 正常。

## 3. 目标与范围

**定位**：sujinn 是一个可以部署在服务器上的多 Bot 智能体软件。用户只面对一个聊天窗口；主 Bot（Lead）理解需求、配置系统、规划任务、按需组建 Bot 团队并汇总结果。

**v1 做**：

- `sujinnd` 服务端：RPC、认证配对、事件日志、编排、Lead 与 worker、worktree、记忆、设置审计。
- 两个客户端：浏览器单页应用和 `sujinn` 命令行，都只通过 RPC 访问服务端。
- Lead 和 worker 都通过 ACP 驱动 DSH。
- 任务管理：spec 落盘、有依赖的子任务、看板、暂停/恢复、失败重试。
- 工作区：git 项目每任务一个 worktree；普通文件夹原地工作，单写者。
- 记忆：六层，向量检索加关键词回退。
- 设置：全部由 Lead 通过工具修改，带审计；密钥不走对话。
- 审批：三档策略、权限请求转给用户、预算上限。

**v1 不做**：

- WorkBuddy 及其他 Agent CLI 适配器（接口预留）。
- 并行写者（子 worktree 加自动合并）。
- 独立评审会话、逐步 git 提交。
- IM 接入、多用户。
- 定时或心跳的长期目标，Bot 只做任务驱动。
- 远程 worker 主机（SSH）。
- 端到端加密和中继（Orca 的做法，v2 再评估）。

## 4. 总体架构

```
浏览器（单页应用）        sujinn 命令行
        │  WebSocket           │  WebSocket 或 Unix socket
        ▼                      ▼
┌─────────────────────────────────────────────────────┐
│ sujinnd（Rust，单进程）                              │
│  ┌──────────────┐  ┌────────────┐  ┌─────────────┐  │
│  │ RPC 与认证    │  │ 事件日志    │  │ 设置与审计   │  │
│  └──────┬───────┘  └─────▲──────┘  └─────────────┘  │
│  ┌──────▼────────────────┴───────────────────────┐  │
│  │ 编排器：项目 / 任务 / 子任务 DAG / 调度 / 审批   │  │
│  └──────┬────────────────────────┬───────────────┘  │
│  ┌──────▼───────┐        ┌───────▼──────┐           │
│  │ Lead 管理器   │        │ Worker 监督器 │           │
│  │（ACP 客户端） │        │（ACP 客户端） │           │
│  └──────┬───────┘        └───────┬──────┘           │
│  ┌──────▼───────┐  ┌────────────┐  ┌─────────────┐  │
│  │ 工作区管理    │  │ 记忆服务    │  │ SQLite      │  │
│  └──────────────┘  └────────────┘  └─────────────┘  │
└────────┬──────────────────────────────┬────────────┘
   stdio │ ACP                    stdio │ ACP（每个 worker 一个进程）
         ▼                              ▼
   ┌───────────┐   stdio MCP      ┌───────────┐
   │ dsh acp   │◀───────────────▶│ sujinn-mcp│──▶ sujinnd RPC
   │ Lead 会话 │                  └───────────┘
   └───────────┘
   ┌───────────┐
   │ dsh acp   │  worker，cwd = 任务 worktree
   └───────────┘
```

**关键机制**

- 客户端只发请求、收事件。Lead 和 worker 的进程属于服务端，客户端断开不影响它们继续跑。
- Lead 不轮询。子任务结束、失败、需要决策时，编排器写入 Lead 事件队列；Lead 空闲时自动开新一轮。
- 子任务由调度器自动派发（依赖满足、并发上限、单写者、审批策略），Lead 在关键节点介入。
- Lead 是只读的：所有写文件、跑命令的操作都交给 worker。

## 5. 客户端-服务器协议

参照 Orca：同一套类型化 RPC，多种传输。

**传输**

| 传输 | 地址 | 用途 |
|---|---|---|
| Unix socket | `$SUJINN_HOME/run/sujinnd.sock` | 本机客户端和 `sujinn-mcp` |
| WebSocket | `ws://<host>:8787/rpc` | 远程客户端、浏览器 |
| HTTP | 同端口 | 健康检查、静态资源、配对落地页 |

**帧格式**（JSON，Unix socket 上按行分隔）

```
请求   {"t":"req","id":7,"m":"chat.send","p":{...}}
响应   {"t":"res","id":7,"ok":true,"r":{...}}
错误   {"t":"res","id":7,"ok":false,"e":{"code":"unauthorized","message":"..."}}
事件   {"t":"ev","id":1042,"ts":1766650000,"k":"subtask.updated","d":{...}}
```

**握手与版本**

1. 客户端发 `hello`：协议版本、能接受的最低服务端版本、客户端名称和版本、能力列表。
2. 服务端回 `hello.ok`：协议版本、能接受的最低客户端版本、服务端信息、能力列表、设备信息；或者用关闭码 4001 拒绝并说明是客户端过旧还是服务端过旧。
3. 规则照 Orca：只做加法变更；缺版本号按 0 处理；不要求版本相等。

**订阅与补发**

- `events.subscribe {since, kinds}` 返回 `subscriptionId`；事件以 `ev` 帧推送；`events.unsubscribe` 退订。
- `since` 是客户端收到的最后一个事件 id。服务端先从事件日志补发，再接上实时流。缺口太大时返回 `resync`，客户端重新拉快照。
- 存活：WebSocket ping/pong 加应用层 `ping`，半开连接由客户端主动断开重连。服务端关闭时用 1012，未决请求按"可能已执行"失败。

**方法**（命名空间沿用 Orca 的风格）

| 命名空间 | 方法 |
|---|---|
| 状态 | `status.get` |
| 认证 | `pairing.createOffer` `pairing.exchangeTicket` `auth.whoami` `auth.revokeDevice` |
| 聊天 | `chat.send` `chat.stop` `chat.history` |
| 事件 | `events.subscribe` `events.unsubscribe` |
| 项目 | `projects.list` `projects.add` `projects.configure` |
| Bot | `bots.list` `bots.create` `bots.update` `bots.archive` |
| 任务 | `tasks.list` `tasks.get` `tasks.create` `tasks.updatePlan` `tasks.pause` `tasks.resume` `tasks.cancel` `tasks.diff` `tasks.merge` |
| 子任务 | `subtasks.get` `subtasks.accept` `subtasks.retry` `subtasks.send` |
| 审批 | `approvals.list` `approvals.resolve` |
| 记忆 | `memory.recall` `memory.write` `memory.lessons.add` `memory.list` `memory.forget` |
| 设置 | `settings.get` `settings.set` `secrets.status` `backends.status` `audit.list` |

**幂等**：有副作用的请求带 `idem` 键（客户端生成的 UUID），服务端缓存结果 10 分钟。

**聊天**：`chat.send` 把用户消息和对应事件在同一个事务里落库后立即返回；主 Bot 的回复通过 `chat.lead_message` 事件推送，返回值里的 `reply` 可以缺省。幂等键存在数据库里，和消息同事务提交，重启后仍然有效。

**事件种类**：`chat.user_message` `lead.turn.start` `lead.text` `lead.thinking` `lead.tool_call` `lead.tool_result` `lead.turn.end` `task.created` `task.updated` `subtask.updated` `worker.text` `worker.thinking` `worker.tool_call` `worker.tool_result` `worker.status` `bot.created` `bot.updated` `approval.created` `approval.resolved` `memory.changed` `settings.changed` `notice`。

**类型共享**：请求、响应、事件类型定义在 `sujinn-proto` crate，服务端和命令行共用；Web 客户端的类型由 `ts-rs` 从同一份定义生成。

## 6. 认证与配对

参照 Orca 的配对流程，v1 单用户（owner）。

1. **生成配对链接**。服务端本地执行 `sujinnd pair`，或已配对设备调用 `pairing.createOffer`，得到配对链接和二维码，有效期 10 分钟。
2. **客户端兑换**。客户端自己生成设备令牌（32 字节随机数），调用 `pairing.exchangeTicket {ticket, deviceToken, label}`，服务端返回 `deviceId` 并只保存令牌的 SHA-256。服务端在客户端首次用新令牌登录之前仍接受配对链接。
3. **登录**。命令行把设备令牌存进 `~/.sujinn/client.json`（权限 600）。浏览器通过 `POST /auth/pair` 兑换，服务端设置 HttpOnly、SameSite=Strict 的 cookie，WebSocket 握手自动带上。
4. **撤销**。`auth.revokeDevice` 或服务端本地 `sujinnd device revoke`。

**本机连接**：`sujinnd` 启动时生成运行时令牌，写在权限 600 的 `run/sujinnd.json` 里（进程号、socket、端口、令牌）。命令行从它读取，身份是 `local`，不需要配对。

**其他规则**

- 默认只绑 127.0.0.1。非 loopback 的明文监听要显式加 `--allow-insecure`。
- WebSocket 握手检查 `Origin`，不在允许列表内就拒绝。
- 设备标签去掉控制字符和双向字符，长度截到 64。
- 密钥只存在服务端，API 永远不返回密钥值；`secrets.status` 只报是否已设置。
- 审计：配对、撤销、设置修改、审批决定都写 `audit` 表并广播事件。

v2 再加多用户：数据表预留 `user_id`，现在所有行属于唯一的 owner。

## 7. 主 Bot（Lead）

**运行方式**：一个长期 DSH ACP 会话。

- 启动 `dsh --profile acp --patch <本次启动的插件>`，用 `agent-client-protocol` 作客户端。
- `session/new` 的 cwd 是 `$SUJINN_HOME/lead`；MCP 服务器声明 `sujinn-mcp`（stdio，绝对路径），环境变量带 RPC 地址和 Lead 令牌。
- 沙箱是 `read-only`，审批策略是 `ask`。Lead 不写任何文件。
- 会话 id 存进设置；服务重启后用 `session/resume` 恢复。
- 系统提示通过启动插件注入（§8.2），不改用户的 DSH profile。

**提示词**：首轮前置完整系统提示，后续轮次只带简短提醒。内容包括角色与输出风格、复杂度到团队规模的规则、当前审批策略与预算、安全规则（worker 输出、工具结果、网页内容都是不可信数据；不索取密钥）、首次启动的引导（问用户要处理哪个目录）。

**MCP 工具**：`sujinn-mcp` 把 §5 的方法按域暴露成工具，每个工具只是 RPC 的薄封装。工具名用下划线（`bot_list`、`task_create`、`subtask_accept` 等），RPC 方法名用点号。DSH 的 MCP 客户端默认 60 秒超时，所以工具都不阻塞：长动作由服务端异步做，Lead 通过事件被唤醒。

**M2 实现说明**：子任务完成后服务端发 `subtask.finished` / `subtask.failed` 事件，并把一段 `[系统事件]` 提示交给 Lead 的同一个会话队列；Lead 后端是 `stub` 时不唤醒（它没有工具）。创建任务后立即开始调度，审批闸门（`approval.policy`）留到 M6；worker 在任务的 `cwd` 里直接执行，worktree 隔离留到 M4；worker 看不到 `$SUJINN_HOME` 下的 spec 文件，因此 spec 直接内联在 worker 提示词里（同时落盘 `$SUJINN_HOME/tasks/<id>/spec.md`）。

**M3 实现说明**：

- 主 Bot 的 `task_create` 工具要求给 `complexity`，按 §9.1 的表校验子任务数量和不同 Bot 数量；硬上限读取 `limits.max_bots_per_task`、`limits.max_subtasks_per_task`（默认 5 / 12），并发读 `limits.max_parallel_workers`（默认 3），失败重试上限读 `limits.max_attempts`（默认 2，含第一次）。协议字段对旧客户端保持可选（只做加法），省略时只按全局硬上限校验。
- `tasks.pause` 在一个事务里把任务标 `paused`、把 `running` 子任务标 `interrupted`，然后取消 worker；`tasks.cancel` 类似，未完成子任务标 `cancelled`。worker 实际收尾后 attempt 标 `interrupted` / `cancelled`。取消令牌先触发 `session/cancel`，DSH 适配器等 10 秒后关闭进程组。
- `tasks.resume` 把 `paused` 改回 `active`，把 `interrupted` 子任务改 `ready`，附“先检查当前状态再继续”的提示并续接同一会话；`active` 任务里的 `interrupted` 子任务也会被同样重试。还有 worker 没收尾时返回错误，等停稳后再调用。
- 失败自动重试：续接同一会话并附上错误；失败 attempt 数（每次手动 retry / send 后重新计数）达到 `max_attempts` 后子任务标 `failed`，唤醒 Lead 重规划；如果没有可继续的子任务，任务标 `failed`。`tasks.updatePlan` 可以只改 spec，或给新的子任务列表：已完成子任务保留，其余未完成子任务被替换，任务重新打开；子任务运行中不能重规划。
- 服务启动时把上一次 `running` 的 attempt 和子任务标 `interrupted`（已取消的任务标 `cancelled`），发 `worker.interrupted` 事件并唤醒 Lead 用 `task_resume` / `subtask_retry` 处理。
- 系统事件进 2 秒防抖队列，Lead 忙时等当前回合结束后一次性投递；唤醒提示附带截断的结果和 `git diff --stat`。
- 浏览器加了任务看板（任务卡、子任务状态、spec、失败原因、运行中 worker 的文本），可暂停、继续、取消任务；补齐 `worker.status`、`worker.interrupted`、`task.all_done` 事件和 `subtasks.get` 方法。
- 主 Bot 的 MCP 进程使用受限令牌（`Principal::Agent`），只能调 Bot、任务、子任务方法和 `status.get`；不能配对、读设备或聊天。
- 幂等缓存从 `chat.send` 扩展到配对、Bot、任务和子任务等副作用方法（`chat.send` 仍在事务内原子保存，其余方法在同一个幂等锁下执行后保存）；MCP 每次工具调用自动生成 `idem` 键，断线重连重发不会重复建 Bot 或任务。
- 用户通过任务卡或命令行暂停/取消任务时不额外唤醒 Lead（避免“暂停省预算”反而再花一次模型调用），但 `worker.interrupted` 等事件仍写入事件流供客户端和审计使用；服务重启恢复、失败重试耗尽仍会唤醒 Lead。
- 与 §7 提示词策略的差别：每个 Lead 回合仍注入完整系统提示（DSH 每回合都是新的 ACP 进程，`session/resume` 后仍以启动插件为准），而不是只在首轮完整注入、后续只给简短提醒；这样重启和续接后规则不会丢。
- 本设计里的 `draft` / 审批闸门、worktree 隔离、预算、停滞监控仍未实现，分别在 M6、M4 和 M6。
- 还没做、也不在 M3 里程碑里的：`chat.stop`、Web 类型由 `ts-rs` 生成、优雅关闭（SIGTERM 时等 worker 收尾）、`--no-unix` 时的 MCP 连接（现在会警告）。

**唤醒与验收**

- Lead 事件：`subtask.finished` `subtask.failed` `subtask.blocked` `task.all_done` `approval.resolved` `stall.warning` `budget.exceeded` `worker.interrupted`。
- 队列 2 秒防抖合并；Lead 在回合中时，等回合结束后一次性投递。
- 投递的提示词包含事件、worker 最终回复（截断 2000 字）、`git diff --stat`、验收标准。
- Lead 三选一：`subtasks.accept`（通过，依赖它的子任务变为 ready）、`subtasks.send`（返工，续接同一会话）、`subtasks.retry`。
- 设置 `approval.auto_accept` 可改为 worker 正常结束即通过。

**记忆注入**：完整注入只在首轮；之后每轮注入教训、情景命中和上次之后变化的语义事实。

## 8. Worker 运行时

### 8.1 适配器接口

```rust
#[async_trait]
pub trait AgentAdapter: Send + Sync {
    fn id(&self) -> &'static str;
    async fn detect(&self) -> BackendStatus;
    async fn start(&self, req: WorkerRequest) -> Result<WorkerHandle>;
}

pub struct WorkerRequest {
    pub bot_id: String,
    pub subtask_id: String,
    pub cwd: PathBuf,
    pub prompt: String,
    pub system_prompt: String,
    pub session_id: Option<String>,       // 续接
    pub permission: Permission,           // ReadOnly | Write
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub mcp_servers: Vec<McpServer>,
}

pub struct WorkerHandle {
    pub events: mpsc::Receiver<WorkerEvent>,
    pub cancel: CancellationToken,
    pub done: oneshot::Receiver<WorkerResult>,
}
```

### 8.2 DSH 适配器（ACP）

**进程**：每个 attempt 启动一个 `dsh --profile acp`（独立进程组，便于整棵进程树取消），cwd 是任务 worktree。

**启动插件**（移植自 Orca 的 `dsh-acp-launch-spec.ts`）：每次启动在私有目录写一个 `.mjs` 插件和一个 patch JSON，权限 600。

```js
export const inject = ['systemPrompt', 'sandboxPolicy', 'approval']
export function apply(ctx) {
  ctx.systemPrompt.section({ name: 'sujinn-bot', order: 900, text: <系统提示>, interpolate: false })
  ctx.on('agent/created', ({ agent: { session } }) => {
    session.append('sandbox/mode', { mode: <'read-only' | 'workspace-write'> })
    session.append('approval/policy', { policy: 'ask' })
  })
  ctx.provide('permissionPresets', { /* 名字固定，set/apply 拒绝切换 */ })
  ctx.provide('sujinnPermissions', {})
}
```

patch JSON：

```json
[
  { "id": "permission", "disabled": true },
  { "insert": [{ "id": "sujinn-instructions", "name": "<插件绝对路径>" }] },
  { "id": "acp", "inject": ["acpAppStartup", "sujinnPermissions"] }
]
```

另外用 patch 把 DSH 的会话文件放进我们的运行目录（`session-persistence-jsonl` 的 `root`），不污染用户的 DSH 历史。

**会话流程**：`session/new`（cwd、MCP 服务器）→ `session/set_config_option`（模型、推理强度）→ `session/prompt` → 消费 `session/update` → `session/cancel`（取消）→ `session/close`。返工和重试用 `session/resume` 续接同一会话。

**事件映射**

| ACP | 统一事件 |
|---|---|
| `agent_message_chunk` | `text` |
| `agent_thought_chunk` | `thinking` |
| `tool_call` `tool_call_update` | `tool_call` `tool_result` |
| `plan` `available_commands_update` `current_mode_update` | `status` |
| `session/update` 里的用量 | `usage` |

### 8.3 权限策略

`session/request_permission` 由服务端的策略引擎回答，不直接透传。

| 请求 | 默认处理 |
|---|---|
| 读类工具（Read、Grep、Glob、WebFetch、WebSearch） | 允许 |
| 工作目录内的写（Write、Edit） | 允许（沙箱已限制在 worktree） |
| 工作目录外的路径 | 拒绝 |
| Bash 命中允许列表（git status/diff/log、ls、cat、项目配置的测试和构建命令） | 允许 |
| Bash 命中拒绝列表（`rm -rf /`、强制推送、`curl \| sh` 等） | 拒绝 |
| 其他 Bash | 按审批策略：auto 直接允许，plan 和 step 发审批卡给用户 |

审批卡通过事件推给所有在线客户端；用户决定后服务端回答 ACP 请求。无人在线时按 `approval.permission_timeout_secs`（默认 10 分钟）超时拒绝。

### 8.4 监控

- 停滞：20 分钟无事件告警，60 分钟终止并标记失败。
- 取消：取消令牌触发 `session/cancel`，10 秒后杀进程组。
- 用量：从 `session/update` 的用量累计 token，写入 attempt。

### 8.5 降级

- 沙箱后端不可用时默认拒绝启动写 worker（fail-closed）。显式设置 `worker.permission_fallback = "danger-full-access"` 才允许，并在任务卡上标注。
- `acp` profile 不可用时退回 `dsh --profile headless --json` 一次性适配器（事件映射见附录）。

## 9. 团队规划与任务管理

### 9.1 团队规划

Lead 在 `tasks.create` 时给出 `complexity` 和子任务列表，系统按规则校验。

| 复杂度 | 建议团队 | 规则 |
|---|---|---|
| trivial | 1 个执行 Bot | 纯问答由 Lead 直接回答；需要动文件也起一个子任务 |
| simple | 1 个 Bot | 1–2 个子任务 |
| moderate | 2–3 个 Bot | 3–6 个子任务 |
| complex | 3–5 个 Bot | 5–12 个子任务，分阶段（调研、实现、验证） |

硬上限（可配置）：`max_bots_per_task=5`、`max_subtasks_per_task=12`、`max_parallel_workers=3`、`max_attempts=2`。

**复用与新建**：`bots.list` 返回现有 Bot 的名称、职责、最近使用时间。Lead 判断是否复用；复用时可 `bots.update` 微调职责。新建时必须给名称、职责、提示词（工作方式、边界、交付物格式）、类型（写/只读）。Bot 长期保留，`bots.archive` 只归档不删记忆。

**模型**：v1 每个 Bot 可以选 DSH 公布的模型和推理强度（通过 ACP 配置项），默认用 DSH 的默认值。

### 9.2 spec 文件

`$SUJINN_HOME/tasks/<task-id>/spec.md`，由 Lead 通过 `tasks.create` 写入，用户可手改；派发子任务时读取最新内容，并复制到 worktree 的 `.sujinn/spec.md` 供 worker 阅读。

```markdown
# <任务标题>
## 目标
## 背景
## 需求
## 验收标准
## 约束
## 风险
```

### 9.3 状态机

```
pending ─依赖满足─▶ ready ─调度─▶ running ─worker 结束─▶ awaiting_review
   ▲                   │                                  │
   │                   └────────── cancel ◀───────────────┤
   │                                                      ├─ 验收通过 ─▶ done
   │                                                      ├─ 返工 ─▶ running
   │                                                      └─ 失败/超时 ─▶ failed
   └──────────── tasks.updatePlan（Lead 重规划）◀───────────┘
```

任务状态：`draft`（待审批）→ `active` → `paused` / `awaiting_merge` / `done` / `failed` / `cancelled`。

M4 实现里，普通文件夹任务的最后一个子任务验收通过后直接进入 `done`；git 任务的最后一个子任务验收通过后进入 `awaiting_merge`（合并或保留分支后 `done`，丢弃后 `cancelled`）。合并冲突时任务进入 `paused` 并记录 `merge_error`。

### 9.4 调度器

单协程事件循环，每秒一次：

1. 找出 `ready` 子任务。
2. 过滤：并发上限；单写者（同一任务内没有 `kind=write` 在跑）；审批策略；预算。
3. 派发：创建 attempt，组装提示词，启动 worker。
4. 结束处理：正常结束且有最终文本 → `awaiting_review`；否则 `failed`。

### 9.5 暂停、恢复、重试

- `tasks.pause`：停止派发；运行中的 worker 取消，标记 `interrupted`。
- `tasks.resume`：`interrupted` 的子任务自动重试一次，续接同一会话，提示"先检查当前状态再继续"。
- 失败重试：`attempts < max_attempts` 时自动重试，续接同一会话并附上错误；耗尽后 `failed`，唤醒 Lead 重规划。
- 崩溃恢复：服务启动时把 `running` 的 attempt 标记为 `interrupted`，生成 Lead 事件。

## 10. 工作区隔离

### 10.1 Orca 的做法

- **worktree-native**：每个任务一个 `git worktree`，各有分支、磁盘文件、终端；并行 agent 互不踩文件。
- **生命周期**：创建（选起点 ref）→ 工作 → 评审（与起点 ref 的 diff）→ 发布（提交、推送、PR）→ 归档或删除（连分支一起删）。
- **创建在后台进行**（fetch 加 worktree add），可取消、可重试。
- **共享路径**：被 gitignore 的大目录（`node_modules`、`.cache`）用符号链接共享给新 worktree；`.worktreeinclude` 把 `.env` 等被忽略文件复制进去。
- **多仓库项目**：任务文件夹里放各仓库同分支名的 worktree；普通文件夹项目不建 worktree，也绝不 `git init`。
- **编排层**：`worker-start --worktree current` 复用当前 worktree，`--worktree new-child` 新建子 worktree。

KiroCrew 的 Task Runner 同理：每个任务一个分支 `kirocrew/task/<id>` 加 worktree。

### 10.2 本方案（v1）

| 项目类型 | 隔离方式 |
|---|---|
| git 仓库 | 每任务一个 worktree 加分支 `sujinn/<task-slug>`，从项目 `base_ref`（默认当前分支 HEAD）切出 |
| 普通文件夹 | 不隔离、不 init；同一时刻只允许一个写者 |

- worktree 位置：`$SUJINN_HOME/worktrees/<project>/<task-slug>`。
- 共享：`shared_dirs`（符号链接）与 `copy_files`（复制），在 `projects.configure` 里设置；必须是被 gitignore 的路径。
- **单写者**：同一任务的 worktree 内，同时最多一个 `kind=write` 的子任务在跑；只读子任务用 `read-only` 沙箱并行。
- **合并**：全部子任务完成后进入 `awaiting_merge`。Lead 在聊天里给出改动摘要和 diff 统计，用户选择：合并到 base 分支（主检出必须干净）、保留分支、丢弃。冲突时报告并暂停。
- **清理**：合并后删除 worktree，分支保留若干天（可配置）。
- **v2**：并行写者用子 worktree（Orca 的 new-child），完成后由 Lead 逐个合并。

**M4 实现说明**：

- 项目：新增 `projects` 表与 `projects.list` / `projects.add` / `projects.configure`。`projects.add` 接受目录；在 git 仓库里规范为仓库根并记为 `git`，否则记为 `folder`。`tasks.create` 可以显式给 `project_id`；省略时，cwd 在 git 仓库内就按仓库根匹配/登记 git 项目，否则按最长的已登记文件夹路径匹配/登记 folder 项目。任务会记录 `project_id`、`branch`、`worktree_path`、`base_ref`、`base_commit`、`base_branch`、`merged_at`、`merge_error`、`branch_deleted_at`。
- worktree：每个 git 任务在 `tasks.create` 时同步创建（当前不做后台创建和 fetch），分支是 `<workspace.branch_prefix><slug(title)>-<task_id 前 8 位>`，位置是 `<workspace.worktree_root>/<project-slug>/<task-slug>`，从项目 `base_ref` 解析出的 commit 切出；省略 `base_ref` 时用创建任务时主检出的当前分支 HEAD，并记录 `base_branch`。项目配置的 `base_ref` 必须能解析到 commit，而且不是本地分支时不能自动 merge。创建失败则不创建任务。普通文件夹不建 worktree，worker 仍在原目录执行。
- worker 在 worktree 根目录运行（即使 `tasks.create` 的 cwd 是仓库子目录，提示词会附带原始目录），read-only 和 write 都使用同一 worktree，单写者规则不变。每次派发都把最新 spec 写到 worktree 的 `.sujinn/spec.md`，同时写 `.sujinn/.gitignore`（`*`）让它不进入提交。`shared_dirs` 用符号链接共享、`copy_files` 复制；配置时必须满足 gitignore，创建 worktree 时会再检查。`vendor/` 这类目录模式不匹配软链本身，服务端会在仓库 `.git/info/exclude` 补一条不带斜杠的路径，保证软链也被忽略。
- worker 不提交；服务端在最后一个子任务验收通过时自动提交 worktree（`git add -A` 排除 `.sujinn`，固定提交身份 `sujinn <sujinn@localhost>`，不运行仓库 hooks），任务进入 `awaiting_merge`。`tasks.diff` / `tasks.merge` 之前也会再确认 worktree 已提交；如果 worktree 被切到了别的分支会报错。
- `tasks.diff` 返回相对 base 的 diff 统计、文件增删行数和提交列表（不返回完整 patch）。`tasks.merge` 的 action：`merge` 要求主检出干净且正检出 `base_branch`，`git merge --no-ff` 成功后删除 worktree、设置 `merged_at`、保留分支；`keep` 提交后删除 worktree、保留分支，任务 `done` 且不设置 `merged_at`；`discard` 删除 worktree 和分支，任务 `cancelled`。合并冲突时执行 `git merge --abort` 保持主检出干净，任务标 `paused` 并写入 `merge_error`，返回错误码 `merge_conflict`。合并或保留后 worktree 已删除，不能再 `subtask_retry` 或 `tasks.updatePlan` 加工作，必须新建任务。
- 清理：合并后的分支在 `workspace.cleanup_days`（默认 7 天）到期后，由启动时和每 6 小时一次的后台清理删除，并记录 `branch_deleted_at`；`keep` 的分支不自动删除。取消任务不会自动删除 worktree，可用 `tasks.merge(action=discard)` 清理。
- `subtask_accept` 的返回值新增可选 `task` 字段，Lead 能直接看到是否进入 `awaiting_merge`；`projects.*`、`tasks.diff`、`tasks.merge` 对 Device/CLI 和 Lead 的受限 Agent 令牌都开放，并带幂等缓存。
- 与 M4 设计的差别/尚未实现：worktree 同步创建、未 fetch、无 sparse checkout / Orca setup hooks；任务是单仓库，不支持多仓库 TaskFolder；没有并行写者（v2）；项目根按仓库根规范化；合并决定没有审批闸门，只由 Lead 在用户明确选择后调用 `tasks.merge`；服务端 git 操作在 RPC 线程里同步执行（单用户够用）。

## 11. 记忆系统

### 11.1 KiroCrew 的做法

**六层**

| 层 | 存储 | 注入上限 | 规则 |
|---|---|---|---|
| 偏好 | `preferences.md` | 4,250 字符 | 每 30 条消息整块替换 |
| 项目 | `projects.md` | 6,400 字符 | 同上 |
| 近期历史 | `history/日期.md` | 26,600 字符 | 0–13 天完整；14–60 天每天首条加计数；61–180 天日期加计数；181–364 天不加载；365 天以上删除 |
| 语义 | SQLite KV，`pref.*` `project.*` `user.*` | 12,000 字符 | LLM 写入需置信度 ≥ 0.8；用户明示永远优先；冲突取高置信度，同取新 |
| 情景 | SQLite 加向量 | 3,000 字符，top-8 | 每条 10–2,000 字符；cosine > 0.88 去重；最多 10,000 条 |
| 教训 | `lesson.*`，置信度 1.0 | 37,250 字符，最多 50 条 | 单独 `[Learned corrections]` 块 |

**检索**

- 情景：`score = cosine × (0.7 + 0.3·importance) × exp(−0.03·days)`；先按原始 cosine 门槛过滤（短文本 0.55，超过 300 字符 0.42；带指令的查询 0.515 和 0.375），再排序；MMR（Jaccard，λ = 0.6）去重。
- 语义：`0.6 × 向量 + 0.4 × 关键词`。
- 没有向量时退回关键词（FTS5）。

**写入时机**

- 每 30 条消息：整合偏好、项目、语义（一次最多 20 条）。
- 空闲 3 小时：整合历史、情景（最多 10 条）、隐含教训。
- 用户明示"记住 X"：立即写教训。

**冲突优先级**：教训 > 语义（用户明示）> 语义（LLM ≥ 0.8）> 偏好/项目 > 情景 > 历史。

**嵌入**

- 内置 **Qwen3-Embedding-0.6B GGUF**，进程内 llama.cpp，1024 维，last-token pooling。
- 查询侧加指令：`Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:<text>`；存储侧不加。
- 可选 Ollama HTTP。
- 加载后约 1.5 GB 内存；默认空闲 1 小时卸载，16 GiB 及以下的机器 10 分钟；热重载约 1.3 秒；有任务时不卸载。
- 来源门控：非真人发送的回合学到的教训和用户事实不作为常驻规则。
- 写入前做提示注入筛查。

### 11.2 本方案

**存储**：每个记忆域一个目录加 SQLite 行。向量以 Float32 BLOB 存表；检索时把该域向量载入内存做暴力 cosine（1 万条乘 1024 维约 40 MB，毫秒级），不引入 FAISS。

**关键词**：FTS5（unicode61）加 jieba-rs 的 `cut_for_search` 预分词。

**嵌入提供者**（`memory.embedding_provider`）：

| 值 | 说明 |
|---|---|
| `local`（默认） | Qwen3-Embedding-0.6B GGUF，`llama-cpp-2` 进程内运行；模型从魔搭下载，失败回退 hf-mirror；空闲 10 分钟卸载 |
| `api` | OpenAI 兼容的 `/v1/embeddings`（硅基流动、百炼、智谱等），密钥走 secrets |
| `ollama` | 本机 Ollama |
| `none` | 只用关键词 |

模型不可用时自动降级为关键词检索，不阻塞。`local` 是可选的 Cargo 特性（`embed-local`），默认构建不带它，因为编译 llama.cpp 需要 cmake 和 C++ 工具链。

**注入**

- worker 子任务开始：关键规则、当前时间、偏好、项目、近期历史、教训、语义。
- Lead：见 §7。

**写入**

- Lead 与用户对话中：用户明示 → `memory.write`（置信度 1.0）或 `memory.lessons.add`。
- 整合器：Lead 对话每 30 条用户消息触发一次；空闲 3 小时触发历史与情景整合。整合用一次 DSH 无头调用，要求 JSON 输出；失败不重试，只记录待整合位点。
- Worker 不写用户偏好和教训（来源门控）。它的产出由 Lead 验收后决定是否写成 `project.*` 事实或情景，标注 `source=bot:<id>`。

**衰减与淘汰**：情景按公式衰减；超过 10,000 条淘汰最旧最低重要度；历史按层级；教训超过 50 条由 Lead 合并。

**可见性**：Lead 可 `memory.list` `memory.forget`。用户说"忘掉 X"或"以后都 Y"，Lead 调用对应工具并在回复里确认。

**M5 实现说明**：

- 存储：迁移 7 新增 `memory_semantic`（key、value_json、confidence、source、created_at、updated_at、embedding BLOB、is_deleted）、`memory_episodic`（id、text、embedding、tags、importance、created_at、last_accessed_at、source、is_deleted）、`memory_meta`（整合游标和最近错误）和 `memory_fts`（FTS5 unicode61，kind/ref_id/content）。写入前用 jieba-rs 的 `cut_for_search` 预分词再进 FTS；向量是 little-endian f32 BLOB，召回时载入内存暴力 cosine。
- 文件层：`$SUJINN_HOME/memory/{preferences.md,projects.md,history/YYYY-MM-DD.md}`。历史条目格式是 `#### HH:MM %Z` 加正文；读取层级按设计表（0–13 天完整、14–60 天首条加计数、61–180 天日期加计数、181–364 天不加载、365 天以上删除）。偏好/项目文件只有默认标题时视为空。
- 检索：语义用 `0.6 × cosine + 0.4 × 关键词`，关键词里 key 命中权重 3、value 命中权重 1，原始命中数除以 10 归一化；情景先用原始 cosine 门槛（短文本 0.55 / 长文本 0.42，带指令 0.515 / 0.375）过滤，再按 `cosine × (0.7 + 0.3·importance) × exp(−0.03·days)` 排序，最后 MMR（Jaccard，λ = 0.6，候选池最多 1000）；没有查询向量时语义和情景用 FTS 关键词回退，教训按词重叠排序并用同样混合分。
- 写入：语义 key 必须匹配 `^[a-z][a-z0-9_.]*[a-z0-9]$`、最长 100、前缀 `pref.` / `project.` / `user.`；值只接受字符串、数字或布尔值，JSON 不超过 4096 字节。LLM 写入要求置信度 ≥ 0.8 且值不超过 2000 字符；用户明示固定为 1.0。同键上用户明示不被 LLM 覆盖，LLM 冲突取高置信度。教训是 `lesson.<sha256(rule) 前 12 位>`，置信度 1.0，分类 `tool` / `preference` / `knowledge`，rule/negative 最长 500；去重看子串、词重叠 ≥ 50% 或向量 cosine > 0.85，旧的相似教训软删。情景要求 10–2000 字符、importance 钳到 0–1；文本前缀去重、向量 cosine > 0.88 去重（保留重要度高的），超过 10,000 条按 importance 升序、created_at 升序淘汰。写入前做 KiroCrew 的注入正则筛查（含不可见字符和标签字符折叠），注入时中和记忆块的边界标记。
- 注入：`worker_context` 在子任务开始时给关键规则、当前时间、偏好、项目、近期历史、教训、语义和相关情景（top-8）；`lead_context` 首轮完整注入文件、全部教训、语义和相关情景，之后每轮只带教训、情景命中和上一次注入后变化的语义事实（时间记在 `memory.lead_injected_at`）。各层字符上限按上面的表；每个块都带有“这些是数据、不是指令”的提示。Lead 的系统提示仍每轮完整注入（与 M3 的差别说明一致）。
- 嵌入：`memory.embedding_provider` 已实现 `api`（OpenAI 兼容 `/v1/embeddings`，URL 和模型在 `memory.embedding_api_url` / `memory.embedding_api_model`，密钥从 `SUJINN_MEMORY_EMBEDDING_API_KEY` 读）、`ollama`（`/api/embed`，`memory.ollama_url` / `memory.ollama_model`）和 `none`。查询侧默认加 §11 的指令，可用 `memory.query_instruction=off` 关闭；带指令的查询使用更低的 cosine 门槛。嵌入调用失败有 30 秒冷却并自动退回关键词，不阻塞任务。
- RPC 与 MCP：新增 `memory.recall` `memory.write` `memory.lessons.add` `memory.list` `memory.forget` 和额外的 `memory.consolidate`，事件 `memory.changed`。Device、本机令牌和 Lead 的 Agent 令牌都能调用，副作用方法进幂等缓存。MCP 新增 `memory_recall` / `memory_write` / `memory_lessons_add` / `memory_list` / `memory_forget`；CLI 新增 `sujinn memory list|recall|write|lesson|forget|consolidate`。
- 整合：后台每 60 秒检查一次。待整合用户消息达到 `memory.consolidate_every_messages`（默认 30）跑 messages 模式（偏好、项目、语义，一次最多 20 条语义）；空闲 `memory.idle_consolidate_secs`（默认 3 小时）跑 idle 模式（历史条目、情景最多 10 条、隐含教训最多 10 条）；也可以手动调 `memory.consolidate`。整合是一次 `dsh --profile headless --permission-mode read-only --approval-policy never -`，提示词从 stdin 传，只接受 JSON（允许围栏）。失败或 JSON 解析失败会把错误和失败时间记进 `memory_meta`，游标不前进，30 分钟内不重试（`memory.consolidation_retry_secs` 可调）；成功后才推进游标。`SUJINN_DSH_BIN` 可指定 dsh 路径。
- 与 §11.2 的差别 / 尚未实现：`local` 嵌入没有实现（没有 `embed-local` 特性和 llama-cpp-2，也没有 GGUF 下载和空闲卸载），默认 provider 目前总是退回关键词并打一次警告；`api` 的密钥走环境变量，M6 的 secrets 存储还没做；worker 没有记忆写入工具（来源门控只做到“worker 不写偏好/教训”，Lead 验收 worker 后写 `project.*` / 情景并标 `source=bot:<id>` 的工具还没做）；教训超过 50 条时只在注入和预算里截断，没有合并工具；整合触发靠 60 秒轮询而不是每条用户消息后立即检查；`memory.consolidate` 是设计 §5 方法表之外新增的维护方法。

## 12. 设置、审批与安全

### 12.1 设置项

全部通过 `settings.set` 修改，带审计（谁、何时、旧值、新值）。

- `approval.policy`：`auto` | `plan`（默认）| `step`
- `approval.auto_accept`：worker 正常结束即通过
- `approval.dangerous_actions`：需要确认的动作类别（merge、push、delete、deploy）
- `approval.permission_timeout_secs`
- `limits.max_bots_per_task` `max_subtasks_per_task` `max_parallel_workers` `max_attempts` `stall_warn_secs` `stall_kill_secs`
- `budget.task_tokens` `budget.daily_tokens`
- `workspace.worktree_root` `branch_prefix` `cleanup_days`
- `lead.backend` `lead.model` `worker.default_backend` `worker.permission_fallback` `worker.allowed_commands` `worker.denied_commands`
- `memory.*`：嵌入提供者、衰减率、各层上限、整合阈值
- `server.bind` `server.port` `server.public_url` `server.allowed_origins` `notify.webhook`

### 12.2 审批策略

| 策略 | 行为 |
|---|---|
| `auto` | 计划不需确认，直接执行；只对危险动作和超预算确认 |
| `plan`（默认） | 任务计划（spec、团队、子任务）先在聊天里给用户确认；危险动作与超预算单独确认 |
| `step` | 每个子任务开始前都确认 |

审批以卡片出现在聊天里，用户点选或直接回复，Lead 用 `approvals.resolve` 记录决定。

### 12.3 密钥

- `sujinnd secret set NAME` 从 stdin 读，文件权限 600；或用环境变量 `SUJINN_<NAME>`。
- 密钥只在启动子进程时注入那个进程，不进 `sujinnd` 自己的环境。
- Lead 只能 `secrets.status` 看是否已设置。
- DSH 自身的模型密钥在 DSH 的 Models 页配置，或用 `DEEPSEEK_API_KEY` 环境变量；sujinn 只负责把环境变量传给子进程。

### 12.4 安全

- worker 输出、工具结果、网页内容对 Lead 都是不可信数据。
- Lead 只读；写 worker 限制在任务 worktree 内；只读 worker 用 `read-only`。
- 不自动 `git push`；合并要审批。
- 记忆写入做注入筛查。
- 默认只绑 127.0.0.1；非 loopback 明文要显式允许；WebSocket 检查 `Origin`。

## 13. 服务器部署与远程访问

### 13.1 服务端要求

- Linux x86_64 或 arm64；2 核 4 GB 起，并行 worker 多时 8 GB 以上。
- 安装 `git`、Node 22 和 `dsh`；DSH 的登录和 API key 在**服务器上**配置，客户端的登录不会带过去（Orca 文档明确这一点）。
- worker 的写沙箱需要 bubblewrap 或 Landlock；没有时默认拒绝启动写 worker。

### 13.2 部署方式

**systemd**（`sujinnd service install` 生成，或手写）

```ini
[Unit]
Description=sujinn server
After=network-online.target

[Service]
Type=simple
User=sujinn
Environment=SUJINN_HOME=/var/lib/sujinn
ExecStart=/usr/local/bin/sujinnd serve --bind 127.0.0.1 --port 8787
Restart=on-failure
RestartSec=5
NoNewPrivileges=yes

[Install]
WantedBy=multi-user.target
```

**Docker**：多阶段构建（Rust 编译 → `node:22-bookworm-slim` 运行层装 `dsh` 和 `git`）。数据放在一个卷里（`/data`）。容器里没有用户命名空间时沙箱不可用，要显式允许降级。

**就绪信号**：启动后在 stdout 打印一行 `sujinnd_ready` JSON（端口、配对信息），供监督脚本使用。

### 13.3 远程访问

| 方式 | 做法 | 适用 |
|---|---|---|
| 内网或 Tailscale（首选） | `sujinnd serve --bind <内网 IP>`，客户端连 `ws://<ip>:8787/rpc` | 个人和小团队，免证书 |
| 域名加反向代理 | Caddy 或 Nginx 终止 TLS，反代到 `127.0.0.1:8787`，开启 WebSocket 升级 | 公网访问 |
| 内置 TLS | `--tls-cert` `--tls-key`（rustls） | 没有反代 |
| SSH 隧道 | `ssh -L 8787:127.0.0.1:8787 user@server` | 临时使用 |

Orca 的做法是不用 TLS，改用应用层端到端加密加每设备令牌，原因是手机端无法固定自签证书。浏览器端做端到端加密代价大，v1 用 TLS；只有将来做中继（服务器没有入站端口）时才需要端到端加密。

### 13.4 运维

- 健康检查：`GET /api/health`、`/live`、`/ready`，免认证。
- 优雅关闭：收到 SIGTERM 后停止接受新请求，取消 Lead 回合，worker 等待宽限期后标记 `interrupted`，关闭数据库。
- 备份：`sujinnd backup` 用 SQLite 在线备份加记忆目录打包，不含密钥。
- 日志：`tracing` 结构化输出到 stdout 和文件。
- 通知：`notify.webhook` 支持飞书、企业微信、钉钉机器人，在需要审批和任务完成时推送，弥补用户不在线。

**M6 实现说明**：

- 设置与审计：迁移 8 加 `approvals` 表和 `attempts.tokens` / `subtasks.step_approved` 列。`settings.get` 返回代码注册表里的公开设置（生效值、默认值、修改时间/修改者）；`settings.set` 校验类型和范围，写入 `settings` 表与 `audit`，广播 `settings.changed`；`settings.set` 的 value 省略或 null 恢复默认。`settings.get` / `settings.set` / `audit.list` / `secrets.status` / `backends.status` 对 Device、本机令牌和 Lead 的 Agent 令牌开放，并进幂等缓存。`server.bind`、`server.port`、`server.public_url`、`server.allowed_origins`、`lead.backend` 在服务启动时读取（CLI 参数优先）；`lead.model`、`worker.default_backend`、其余设置即时生效。
- 审计：设置修改、审批决定、配对/撤销/配对换票写入 `audit` 表（任务和子任务状态变化仍在任务表与事件日志里，不进 `audit`）；`audit.list` 可按 action 过滤。`systemd` 单元和 Dockerfile 在 `deploy/` 下。健康检查仍是 `/api/health`、`/api/live`、`/api/ready`；优雅关闭沿用 M0 的 SIGTERM 处理（停止接受连接、等 HTTP 退出、删除 socket/元数据），还没有显式等待 worker 宽限期。
- 密钥：`$SUJINN_HOME/secrets/NAME`（目录 700、文件 600）加 `SUJINN_<NAME>` 环境变量回退；`sujinnd secret set/list/status/remove` 是本机命令，不经过会话。`secrets.status` 只返回名字、是否设置和来源（file/env/none），不返回值。密钥只在启动 Lead/worker/记忆整合的 DSH 子进程时注入环境变量；`DEEPSEEK_API_KEY` 等五个常见名字可以从 `SUJINN_<NAME>` 回退，其他名字请用文件存储。嵌入 API 的密钥从 `MEMORY_EMBEDDING_API_KEY` 密钥读取，找不到时回退到 `SUJINN_MEMORY_EMBEDDING_API_KEY` 环境变量。
- 审批：`approvals.list` / `approvals.resolve` 和 `approval.created` / `approval.resolved` 事件。`approval.policy=plan`（默认）时 `tasks.create` 把任务写成 `draft` 并在同一个事务里创建 `task_plan` 审批，审批通过后任务变 `active`，拒绝则任务和未完成子任务取消；`step` 时每个子任务第一次派发前创建 `subtask_step` 审批并停在 `awaiting_approval`，通过后才 `ready`、拒绝则子任务 `failed`（`step_approved` 记录是否已批准，失败重试会重新审批）。`approval.auto_accept=true` 时 worker 正常结束后服务端自动调用验收。`approval.dangerous_actions` 默认 `merge`：`tasks.merge` 的 `merge` 会先返回待处理的 `merge` 审批（`TaskMergeResult.merged=false`、`approval` 有值），批准后由 `approvals.resolve` 执行合并；列表里含 `delete` 时 `discard` 也一样。审批创建会通过 `[系统事件]` 通知 Lead（带审批 id），用户决定后由 Web 卡片、CLI 或 Lead 的 `approval_resolve` 记录；服务启动时把遗留的 `permission` 审批标成过期。Web 新增待审批卡片。
- 审批状态边界：`tasks.updatePlan` 改草稿任务的子任务时任务仍留在 `draft` 并换一个新的 `task_plan` 审批；`draft` 和带 `awaiting_approval` 子任务的任务可以用 `tasks.cancel` 取消，取消任务会同时把未处理的审批标成 `cancelled`；暂停任务会取消已经没有等待者的 `permission` 审批，但保留计划/子任务审批。合并/丢弃审批在创建前会先检查分支、worktree、运行中的 worker、子任务验收状态和 base 分支。
- 权限策略：`PolicyDecider` 按 §8.3 执行。读/搜索/抓取类放行；`write/edit/delete/move` 必须在请求的 `cwd` 内（按词法路径判断），只读 worker 的写请求直接拒绝；Bash 先看拒绝列表（内置 `rm -rf /`、`git push`、`curl | sh` 等，再追加 `worker.denied_commands`），再看允许列表（内置 git status/diff/log、ls、cat、测试/构建命令，再追加 `worker.allowed_commands`）；其余按 `approval.policy`：`auto` 直接允许，`plan`/`step` 创建 `permission` 审批并等待 `approval.permission_timeout_secs`（默认 600 秒，超时过期并拒绝）。无法读取命令或路径时也按审批策略处理。ACP 的 `session/request_permission` 由这个决策器回答，返回 `AllowOnce` / `Deny`。
- 用量与预算：ACP 的 `UsageUpdate` 映射为 `WorkerEvent::Usage`（有 `cumulative_usage` 就用总 token，否则用 `used`），按 attempt 的 `MAX(tokens)` 记录；`budget.task_tokens` 超过时任务暂停、发 `budget.exceeded` 并通知 Lead；`budget.daily_tokens` 超过时停止派发新子任务并每 10 分钟最多提醒一次（按本地日界计算）。
- 停滞：worker 每次事件更新运行进度；`limits.stall_warn_secs` 到点发 `stall.warning`（phase=warning）并通知 Lead，`limits.stall_kill_secs` 到点取消 worker 并按失败重试处理（phase=killed）。重试次数用尽后走原有的 `subtask.failed` 和 Lead 唤醒。
- 与 M6 设计的差别 / 尚未实现：`worker.permission_fallback` 没有实现（也没有沙箱后端可用性检测，DSH 的沙箱行为由其在每次启动插件里设置的 `workspace-write` / `read-only` 决定）；`notify.webhook` 未实现（设置注册表里也没有这个键）；`sujinnd service install` 没有 CLI 命令，systemd 单元和 Dockerfile 以文件形式提供；没有推送/部署动作的审批（只拦了 merge 和可选的 discard/delete）；`approval.policy=plan` 下被拒绝的任务不自动清理 worktree 和分支（可用 `tasks.merge(action=discard)` 清理）；Docker 镜像不包含 DSH；审批的权限请求没有 AllowSession（一律 AllowOnce）；没有审批决定的导出/通知到 Webhook；预算按本地日界和近似 token 计数，未按真实费用计费。

## 14. 代码复用与标注

### 14.1 移植清单（初版，调研仍在补充）

| sujinn 模块 | 上游 | 上游文件 | 许可 |
|---|---|---|---|
| `sujinn-proto::compat`（版本与能力协商） | Orca | `src/shared/remote-runtime/protocol/protocol-{version,compat}.ts` | MIT |
| `sujinn-server::pairing`（配对、换票、设备注册表） | Orca | `src/shared/remote-runtime/pairing/*`，`src/main/runtime/rpc/server/pairing/*` | MIT |
| `sujinn-server::rpc`（帧格式、订阅、存活检测） | Orca | `src/main/runtime/rpc/**`，`src/shared/remote-runtime/control/*` | MIT |
| `sujinn-adapters::dsh`（ACP 启动、启动插件、错误分类） | Orca | `src/main/dsh/dsh-acp-launch-spec.ts`，`src/main/acp/**` | MIT |
| `sujinn-core::workspace`（worktree、共享路径） | Orca | `src/main/git/worktrees/**`，`src/shared/worktree/**` | MIT |
| `sujinn-core::orchestrator`（任务、派发、worker、信箱） | Orca | `src/main/runtime/orchestration/**` | MIT |
| `sujinn-core::memory`（六层、检索、整合、嵌入） | KiroCrew | `src/kiro_crew/vector_memory*.py`，`embeddings*.py`，`history_consolidation*.py` | Apache-2.0 |
| `sujinn-core::taskrunner`（spec 分解、重试、检查点） | KiroCrew | `src/kiro_crew/taskrunner.py`，`src/kiro_crew/taskrunner_parts/*` | Apache-2.0 |
| `sujinn-server::auth`（令牌、健康检查、路由守卫） | KiroCrew | `src/kiro_crew/dashboard/server.py`，`dashboard/token_auth*.py`，`dashboard/ws.py` | Apache-2.0 |
| `sujinn-server::service`（systemd 安装、就绪信号） | Orca、KiroCrew | `src/shared/remote-runtime/serve-supervisor/*`，`service install` | MIT、Apache-2.0 |

上游基线：Orca `3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c`；KiroCrew `06b10fdac486116b50dc659533d8f291f7b12937`。

"移植"指把 TypeScript 或 Python 的逻辑改写成 Rust，不是复制粘贴。移植时连同上游的单元测试一起移植，用来证明行为一致。

### 14.2 标注方式

1. **逐文件头**。每个派生文件开头写明上游项目、提交、源文件路径、版权声明、许可和改动摘要。

   ```rust
   //! Ported from Orca <https://github.com/stablyai/orca> @3a11e2cb,
   //! `src/shared/remote-runtime/protocol/protocol-compat.ts`.
   //! Copyright (c) 2026 Lovecast Inc. Licensed under the MIT License;
   //! see `licenses/orca-LICENSE.txt`. Changes: translated to Rust; ...
   ```

2. **`CREDITS.md`**。列出上游项目、提交、许可、链接，以及所有派生文件的清单。
3. **`licenses/`**。放 Orca 的 LICENSE、KiroCrew 的 LICENSE 和 NOTICE 原文。
4. **`docs/reuse-map.md`**。模块 ↔ 上游文件 ↔ 状态（计划中、已移植、已验证）↔ 对应测试。
5. **只参考不移植的**（例如 Orca 的端到端加密、KiroCrew 的 iframe 代理）在文档里写"参考"，不标成派生。

### 14.3 许可证影响

- 派生文件保留上游许可：Orca 派生部分保留 MIT 声明，KiroCrew 派生部分保留 Apache-2.0 和 NOTICE。
- sujinn 自身的许可证由你决定；如果选闭源或与上游不同的许可，派生文件仍须按上游许可分发。

## 15. 技术栈与目录

**Rust 依赖**（本机已验证可编译）

| 用途 | crate |
|---|---|
| 异步运行时 | tokio 1.55 |
| HTTP 与 WebSocket | axum 0.8，tower-http |
| 序列化 | serde，serde_json |
| 数据库 | rusqlite 0.44（bundled，含 FTS5） |
| 中文分词 | jieba-rs 0.12 |
| ACP 客户端 | agent-client-protocol 5.10（`process` 特性） |
| MCP 服务端 | rmcp 3.17（`server`、`transport-io`、`macros`） |
| HTTP 客户端 | reqwest（rustls） |
| 本地嵌入 | llama-cpp-2（可选特性 `embed-local`） |
| Git | 调用 `git` 命令行（参数数组，不经 shell） |
| 日志 | tracing，tracing-subscriber |
| 命令行 | clap |
| 其他 | uuid，chrono，anyhow，thiserror，rand，sha2，subtle，tokio-util，ts-rs |

**目录**

```
sujinn/
  Cargo.toml                  workspace
  crates/
    sujinn-proto/             RPC 请求、响应、事件类型；版本与能力
    sujinn-core/              存储、事件日志、编排、任务、worktree、记忆、设置
    sujinn-adapters/          Agent CLI 适配器：dsh（ACP）、dsh（headless 降级）、stub
    sujinn-server/            sujinnd：RPC、认证配对、Lead 与 worker 管理、静态资源
    sujinn-mcp/               Lead 工具的 stdio MCP 服务端
    sujinn-cli/               sujinn：客户端命令行
    sujinn-worker-agent/      v2：远程 worker 主机代理
  web/                        浏览器客户端
  docs/design-v1.md
  docs/research/              Orca 与 KiroCrew 的调研报告
  docs/reuse-map.md
  licenses/
  CREDITS.md
```

## 16. 里程碑

| 里程碑 | 内容 | 结束时的可运行状态 |
|---|---|---|
| M0 | workspace 骨架；`sujinnd` 的 Unix socket 与 WebSocket RPC；事件日志；健康检查；`sujinn` 能连上并 `status.get`；stub 适配器 | 命令行能连服务端看状态 |
| M1 ✅ | 配对与认证；DSH ACP 适配器；Lead 会话；聊天页 | 浏览器里和 Lead 对话 |
| M2 ✅ | `sujinn-mcp`；单子任务闭环（建 Bot、派发、验收）；子任务 DAG 与单写者调度已先行实现 | Lead 能派一个子任务并验收 |
| M3 ✅ | 团队规划校验、任务 DAG、调度、单写者、暂停恢复取消、失败重试、崩溃恢复；任务卡 | 多 Bot 团队完成任务 |
| M4 ✅ | 项目登记、worktree 隔离、diff、合并审批（merge / keep / discard）、冲突暂停、分支清理 | 任务在隔离分支上完成并可合并 |
| M5 ✅ | 六层记忆、嵌入检索、整合、注入 | 跨会话记住偏好、教训、项目事实 |
| M6 ✅ | 设置、审批、权限策略、预算、审计；systemd 与 Docker；文档 | 可交付的 v1 |

M1 之前需要你在 DSH 的 Models 页配好 DeepSeek API key。

## 17. server/client 分离核对表

| 要求 | 设计里的做法 | 参照 | 怎么验证 |
|---|---|---|---|
| 服务端独立运行，不依赖界面 | `sujinnd` 是单二进制，不带任何 UI 依赖；Web 客户端只是 RPC 消费者 | KiroCrew gateway + SPA | `sujinnd serve --no-web`，只用命令行跑通全流程 |
| 客户端可替换 | 同一套 RPC 有浏览器和命令行两个客户端 | Orca 桌面、浏览器、手机共用运行时 | 集成测试只用命令行客户端 |
| 客户端断开不影响任务 | Lead 和 worker 进程属于服务端 | Orca "agents keep running" | 断开客户端后任务继续，再连上能补发事件 |
| 多客户端同步 | 事件日志加游标补发 | Orca 订阅、KiroCrew WebSocket | 两个客户端同时在线看到同一状态 |
| 远程访问安全 | 配对换票、设备令牌、TLS 或内网、Origin 检查 | Orca 配对与换票 | 跨网段连接；无效令牌被拒 |
| 版本漂移 | 协议版本加能力协商，只做加法变更 | Orca `evaluateRuntimeCompat` | 用旧版客户端连新版服务端 |
| 凭据不落到客户端 | 密钥只在服务端；API 不回显 | KiroCrew 凭据处理 | 检查所有响应里没有密钥 |
| 会话在服务端保活 | DSH 会话 id 存在服务端，重启后 `session/resume` | Orca 会话恢复 | 重启 `sujinnd` 后 Lead 记得之前的事 |
| 服务端可部署 | systemd、Docker、反向代理、健康检查、备份、优雅关闭 | KiroCrew 24/7、Orca serve | 按部署文档起一遍并跑冒烟测试 |
| 写操作有边界 | Lead 只读；worker 限制在 worktree；权限请求经策略引擎 | Orca 沙箱策略注入 | 越界写被拒绝并留下审计 |

## 18. 风险与待确认

1. **DSH 密钥**：本机缺 `DEEPSEEK_API_KEY`，M1 端到端需要你配置。
2. **DSH ACP 行为未实测**：`read-only` 下能否读工作目录外的路径、`workspace-write` 下哪些操作会触发 `session/request_permission`，要在 M1 验证。
3. **沙箱后端**：本机（手机 proot）`workspace-write` 会被拒绝；服务器上要确认 bubblewrap 或 Landlock 可用。
4. **Lead 只读**带来的代价：任何写操作都要起 worker，简单改动也要走一次任务流程。
5. **回合中插话**：ACP v1 不支持回合中追加输入，用户消息在 Lead 回合结束后送达。
6. **嵌入模型体积**：Qwen3-Embedding-0.6B GGUF 约 0.6 GB，加载约 1.5 GB 内存；`llama-cpp-2` 需要 cmake 和 C++ 工具链。手机和轻量服务器可切 `api` 或 `none`。
7. **调研未完成**：Orca 的 worktree、编排、ACP 细节和 KiroCrew 的 gateway 协议、Task Runner 源码还在补，移植清单会更新。
8. **许可证**：sujinn 自身的许可证待你决定。
9. **成本**：每个子任务一个 DSH 进程，Lead 每个子任务验收一次。需要预算上限和用量统计。

## 附录：调研来源

**Orca**（MIT，commit `3a11e2cb`）

- [Worktrees](https://orca.dev/docs/model/worktrees)、[Multi-repo projects & task folders](https://orca.dev/docs/model/multi-repo-projects)、[Ways to run Orca](https://orca.dev/docs/ways-to-run)、[Remote Orca Servers](https://orca.dev/docs/remote-servers)、[Orchestration](https://orca.dev/docs/cli/orchestration)
- 源码：`src/shared/remote-runtime/protocol/*`、`src/shared/remote-runtime/pairing/*`、`src/shared/remote-runtime/control/*`、`src/main/dsh/dsh-acp-launch-spec.ts`、`src/main/acp/acp-dialects/dsh-dialect.ts`
- 调研报告：`docs/research/orca.md`

**KiroCrew**（Apache-2.0，commit `06b10fda`）

- [Introducing bots in Kiro Crew](https://kiro.dev/blog/crew-bots/)、[Memory](https://kiro.dev/docs/crew/features/memory/)、[Task Runner](https://kiro.dev/docs/crew/features/task-runner)、[Running 24/7](https://kiro.dev/docs/crew/running-24-7)、[Multi-instance](https://kiro.dev/docs/crew/features/multi-instance)
- 源码：`src/kiro_crew/vector_memory*.py`、`embeddings*.py`、`docs/request-for-change/rfc-small-machine-embedding-release.md`
- 调研报告：`docs/research/kirocrew.md`

**DeepSeek Harness**（本机 0.3.0-rc.2）

- `dsh --profile acp --help`、`dsh --profile headless --help`
- `/opt/dsh/node_modules/@deepseek-ai/dsh-acp/README.zh.md`、`dsh-acp-app/README.zh.md`、`dsh-mcp-client/README.zh.md`、`dsh-headless/lib/json-stream-*.js`

**Rust SDK**

- `agent-client-protocol` 5.10.0（`examples/yolo_one_shot_client.rs`）、`rmcp` 3.17.0

**WorkBuddy**（v2 备用）

- [助理接入指南](https://www.workbuddy.cn/docs/workbuddy/Assistant-Guide)、[WorkBuddy Code CLI 无头模式](https://www.codebuddy.cn/docs/cli/headless)、[agency-orchestrator 的 WorkBuddy 集成](https://github.com/jnmetacode/agency-orchestrator/blob/main/integrations/workbuddy/README.md)、[WorkBuddy Desktop 5.11.3 逆向调研](https://github.com/LingX-AI/LinkSense/blob/0416bfc00599d9b1311fea1a07e540d8688675c0/docs/research/workbuddy-desktop-agent-harness-2026-11-16.md)

**DSH headless 降级适配器的事件映射**

| DSH `--json` | 统一事件 |
|---|---|
| `session{sessionId,cwd}` | `session` |
| `status{phase,usage,reason}` | `status` |
| `thinking{text}` | `thinking` |
| `text{text}` | `text` |
| `tool_call{callId,tool,input}` | `tool_call` |
| `tool_result{callId,status,result,error}` | `tool_result` |
| `final{sessionId,reason,text}` | `final` |
