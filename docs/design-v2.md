# sujinn 设计文档 v2：手机里的任务助理

> 日期：2026-12-28（Asia/Shanghai）。状态：**提议**，尚未实现；v1 的 `design-v1.md` 作为历史保留。**已确认**：可选 CLI 采用 App 内点击下载、允许自有账号、服务线前移到 R2 内测（R3 视门禁公开）。
> 依据：`deep-00-synthesis.md`、`deep-04-china-market.md`、`deep-07-mobile-runtime.md`、`deep-08-trust-compliance.md`、五份 `cost-eval-*` 调研、`eval-standard-v1.md`。
> 一句话：**Android 原生 App + 手机内置 Linux 运行时（tawcroot）+ Rust 引擎 + DSH（ACP）；默认任务执行和数据留在手机，云端只做账号、订阅、模型网关和计费；可选第三方 CLI 服务由用户在 App 内点击、从官方源下载，不随包分发；允许自有账号。**

## 0. 结论与决策摘要

1. **产品**：只对用户暴露一个主 Bot 和一个对话流；没有工作区、项目、会话、Bot、子任务、模型选择。用户只做三件事：**交给它 → 看交付 → 确认/退回**。
2. **首版任务**：5 类可验收任务——文件/文档转换、表格整理、票据归档、资料调研成稿、定时摘要/跟进。跨 App 读屏、代点、电商/差旅/支付不做。
3. **本地执行**：Android App + tawcroot 内的 `sujinnd`（Rust）+ `dsh`（Node，MIT）+ 固定工具集；模型调用走**云端模型网关**，不把厂商 API Key 放进手机 guest。
4. **云端只做控制面**：账号、订阅/支付、模型网关、任务级短期令牌、用量与账单、App 配置。**云端不执行任务、不存用户文件。**
5. **一个主 Bot**：Lead 是长期 DSH ACP 会话；任务由内部模板/Worker 执行，用户看不到 Bot 和子任务。可选 CLI 服务只作为内部 Worker 的 AgentBackend，不新增用户可见 Bot；多 Agent 只作为可并行文件批处理的内部手段。
6. **经验记忆**：只保存已验证的 Task Playbook（阶段、步骤、前置条件、AVOID、验收）和少量事实/偏好；任务状态单独。**聊天记录不自动变成经验**；文件优先 + SQLite FTS5，不先上向量库/图数据库。
7. **安全底线**：tawcroot 不是沙箱；**默认路径**不开放任意 shell 和任意生成代码，只用固定工具/已审核脚本；危险操作逐次原生确认；不申请无障碍、读屏、全量存储。可选 CLI 服务是用户显式安装的第三方高级服务，另行授权、隔离与披露，不进入默认固定工具路径。
8. **技术栈**：Kotlin + Jetpack Compose；tawcroot + Ubuntu 24.04 minimal；Rust 引擎；DSH ACP；云端 Rust/Axum + PostgreSQL + Redis；本地 SQLite + 文件；模型网关 OpenAI 兼容。
9. **先做评测**：R0 先做 `sujinn-eval`、5 类模板、成本账本和 40+8 任务，在开发机上跑四臂；通过后再做手机 App。成本口径按 `eval-standard-v1.md`。
10. **两个关键前置决定**：是否接受“云控制面 + 模型网关”（C 端套餐必需，未决）；许可证（2026-12-30 已定：客户端+引擎采用 AGPL-3.0-only，仓库根 `LICENSE` 已切换；云端控制面按闭源规划；tawcroot 源码为 MIT，TAWC 完整 APK 因 `termux-extrakeys` 为 GPL-3.0，本仓库只编译 tawcroot，组合方式仍建议律师确认）。
11. **可选 CLI 服务（已确认方向）**：用户在 App 内点击，从厂商官方源下载经审核的第三方 CLI；支持 sujinn 网关与用户自有账号两条模型通道。第三方代码不进入 sujinn 的 APK、基础 rootfs、仓库或镜像；该服务线从 R4 前移到 R2 内测，R3 视隔离/许可/ToS/商店门禁公开（见 §5.4）。

## 1. 产品边界

**定位**：装在 Android 手机里的私有任务助理——把手机里的文件变成可验收的交付物，并记住“你这里”的做法。

**目标人群**（优先级）：高频办公/知识工作者、自由职业者；其次企业/团队与工作手机渠道；再次数字化程度较高的小微经营者。暂不做泛 C、未成年人、情感陪伴。

**商业模式（待验证）**：订阅 + 任务额度；39/68/198 元/月为候选；不卖“无限量”，默认便宜模型，旗舰只做复杂任务/升级包；企业/工作手机后置。

**首版不做**：跨 App 自动化、银行/支付操作、通用聊天、平台内置/IM、公共技能/CLI 服务市场、多 Bot 展示、桌面替代、离线本地大模型、多设备同步、企业管理员后台。可选 CLI 服务默认关闭，App 内点击下载，按 R2 内测前移。

**首版只执行 5 类模板**；未匹配的请求先说明能力边界/澄清，不落任何写操作；后续再加通用规划模板。

**成功定义**：独立验收通过（`accepted`）；`merged` 等交付状态另记。只有验收通过才计“成功任务”，模型自报“完成”不算。

**可选 CLI 服务（高级，前移）**：用户在 App 内点击下载并启用经 sujinn 审核的第三方 CLI，作为内部 Worker 后端；支持自有账号；不新增 Bot/会话/项目。默认关闭，默认产品路径仍是 DSH + 固定工具；第三方 CLI 代码不随 APK、基础 rootfs 或仓库分发。

## 2. 系统总览

```
                         ┌──────────────────────────────┐
                         │ Sujinn Cloud（境内）          │
                         │  账号/订阅/支付  ←→  模型网关   │
                         │  PostgreSQL / Redis / 对象存储 │
                         └──────────────┬───────────────┘
                                        │ HTTPS（任务令牌、模型调用、用量、账单）
┌──────────────────────────── Android 手机 ─────────────────────────────┐
│ Sujinn App（Kotlin / Jetpack Compose）                                │
│  对话 · 任务卡 · 交付物 · 审批 · 设置 · “它学会的做法”                    │
│  原生控制层：账号 · Keystore · 任务令牌代理 · 通知 · FGS · SAF · 设备探针  │
│         │ 本机 IPC：abstract socket（@sujinn.engine / @sujinn.control） │
│         ▼                                                             │
│ tawcroot guest（Ubuntu 24.04 minimal，版本槽）                         │
│   sujinnd（Rust）                                                     │
│    ├─ Chat/Lead（DSH ACP 会话，长期；用户只见一个主 Bot）                 │
│    ├─ Task/Template → Worker 会话（AgentBackend；默认 DSH ACP，内部）     │
│    ├─ Verify（独立验收）· Approval · Artifacts                         │
│    ├─ Experience / Facts / State（文件 + SQLite FTS5）                  │
│    ├─ Usage / Cost Ledger / Events（usage.recorded, task.outcome）       │
│    ├─ DSH ACP ──> dsh（Node 24，MIT；无 dsh web、无用户配置）             │
│    │    └─ 固定工具：文件/文档/表格/OCR/检索；默认路径无任意 shell         │
│    ├─ Service Manager（目录/官方源下载/校验/许可证确认/启停/卸载）         │
│    └─ 可选 CLI 服务槽（App 内点击下载；默认关闭；独立 workspace）           │
│   工作区/交付物（App 私有目录；导入/导出经 SAF；/sdcard 不作工作区）         │
└───────────────────────────────────────────────────────────────────────┘
```

**关键原则**

- **执行平面在手机**：任务、文件、记忆、工具、审计都在手机；云端只是模型与账号控制面。
- **控制平面最小化**：默认路径 C 端用户不配置 API Key；云网关持有厂商 Key，按任务发短期令牌；可选 CLI 服务的自有账号模式单独授权。
- **可选 CLI 服务不随包**：用户主动从厂商官方源下载；sujinn 不带第三方 CLI 代码/二进制/镜像；默认关闭；不在主对话暴露后端选择。
- **一个主 Bot**：Lead 只负责对话、澄清、选模板、汇报；写文件和执行由内部 Worker 做。
- **模板优先**：首版 5 类任务由模板/固定工具完成；自由规划只作后备，不向用户展示规划细节。
- **可验收、可回退**：先 staging，验后交付；原文件只读；删除/覆盖/外发逐次确认。

**部署模式**

| 模式 | 执行 | 模型 | 用途 |
| --- | --- | --- | --- |
| Consumer（v1） | 手机 guest | 云模型网关（任务令牌） | 正式 C 端；账号/订阅 |
| Dev/Eval | 开发机 Linux/容器 | 开发网关或测试通道 | 先做 40+8 评测；不依赖手机 |
| Pro/BYOK（后续） | 手机 guest | 原生代理 + 用户 Key | 技术用户/离线；v1 不做 |
| Local model（后续） | 手机 guest | 本地 1–7B 辅助 | 只做分类/抽取/摘要，不做主循环 |
| Optional CLI（R2 内测） | 手机 guest 独立服务槽 | 云网关（若兼容）或用户自有账号 | App 内点击下载；不随包分发；R3 视门禁公开 |

## 3. 手机侧

### 3.1 Android App（Kotlin + Compose）

- **UI**：Material 3 / Compose；单对话流；任务卡显示“要交付什么、验收标准、需要你提供什么、预计耗时/耗电、本月剩余额度”；交付页显示文件、校验证据、抽检结果；审批用底部弹层。没有项目/会话/Bot/模型列表，不显示 token/模型名。设置里增加“高级 → CLI 服务”（来源、许可证、大小、权限、状态、模型通道；安装/更新/启用/禁用/卸载；自有账号的登录/授权状态）；主对话不出现该入口。
- **原生控制层**：账号登录（手机号/SMS，后续微信）、订阅与支付、Keystore（用户登录态；不把长期厂商 Key 放手机）、任务令牌代理、审批弹窗、通知、前台服务、SAF 文件选择/导出、设备探针、更新与诊断、受控网络代理（Web fetch/search 的域名 allowlist 与审计）。
- **本地 IPC**：
  - App → Engine：`@sujinn.engine`（abstract Unix socket），JSON-RPC；`chat.send`、`events.subscribe`、`tasks.get`、`artifacts.open/export`、`approvals.resolve`、`experience.list/update`、`usage.summary`。
  - Engine → App：`@sujinn.control`，`token.mint`（按任务/对话/记忆申请云模型令牌）、`approval.request`、`notify`、`device.sample`、`net.fetch/search`（受控代理）等。
  - 两个方向都用随机 per-launch token；外部网络不暴露。abstract socket 避免 Unix 路径 108 字节和明文端口问题。
- **进程**：App 进程（UI/控制层/令牌代理）+ guest 进程（engine/DSH/tools）。可选 CLI 服务同样按任务启停；没有独立的“常驻服务”；用户任务期间持有 FGS，空闲 10–15 分钟停 DSH。
- **权限**：`INTERNET`、`POST_NOTIFICATIONS`、`FOREGROUND_SERVICE` + `dataSync` 类型；SAF 导入/导出；默认不申请无障碍、读屏、通知读取、通讯录、短信、位置、相机/麦克风、全盘存储。定位/相机等如需，后续按任务单独申请。
- **后台限制**：Android 15 `dataSync` 6 小时/24 小时、Android 12+ phantom 32、Doze、OEM 电池策略。**不承诺 24/7、不承诺精确准点、不承诺关掉 App 后继续**；30 分钟级文件任务优先，长任务拆分；定时任务用通知/WorkManager 做 best-effort。
- **更新**：APK 更新；rootfs 双版本槽 + 校验；用户数据在 `$SUJINN_HOME`，不随 rootfs 覆盖；失败回滚；无 apt、无自更新 APK；默认不下载可执行代码。**唯一例外**：可选 CLI 服务由用户主动发起，从厂商官方源下载到独立服务槽，需许可证确认、完整性校验、版本锁定，可一键卸载；Service Manager 不提供任意 URL/任意包安装。

### 3.2 Guest 运行时（tawcroot）

- **运行路线**：tawcroot 优先（本机 DSH Go 已用；启动引擎约 3–4 秒）；PRoot 仅老设备兜底；AVF 需要特权授权，不作为默认路径。
- **rootfs**：Ubuntu 24.04 minimal（或 Debian 12）；Node 24.22.3；Python 3.12；固定工具集；无 apt、无全局包管理器、无用户安装权限；版本槽 + SHA-256 校验。可选 CLI 不预装，由 Service Manager 安装到独立服务槽；Service Manager 内部只用受控的 registry 客户端解析审核目录，不开放终端或通用 npm/apt 安装。
- **默认工具集**（首批，全部内置、版本化）：
  - 文件：清单、复制/移动/重命名（默认副本）、哈希、压缩/解压、去重、路径校验；
  - 文档：PDF 文本/图片读取、DOCX/XLSX/PPTX 读写、CSV/表格、格式转换（`.doc/.xls/.ppt` 旧格式和 WPS 复杂版式首版可能不支持）；
  - OCR：RapidOCR/ONNX（Apache-2.0，中文）作为可选工具包；首版先支持数字文档，扫描件按评测决定；
  - 检索：Web 抓取走原生受控网络代理；不直接给任意 shell；
  - 脚本：**默认路径仅仓库内审过的模板脚本**；可选 CLI 服务内部产生的代码只能在服务槽/专用 workspace 运行，不进默认工具面。
- **可选 CLI 服务槽（R2 内测）**：App 内点击下载；独立 home/workspace 与服务 root（优先独立服务 rootfs，或经验证看不到 `$SUJINN_HOME` 的路径视图）；只暴露任务 staging；不可见 sujinn DB/Keystore/登录态/其他服务，也不挂载整块 `/sdcard`；默认关闭，按任务启停；工具调用通过 ACP 交 engine 审批。服务是用户信任的第三方代码，路径隔离不是沙箱。
- **无沙箱**：tawcroot/PRoot 同 UID，不是安全边界；`/sdcard` 是 FUSE（无硬链接/符号链接、通常 noexec），不作为工作区；`/proc/<pid>/environ` 是内核真实值。安全靠原生边界、最小权限、固定工具、审批、不把 sujinn 长期密钥放 guest；可选 CLI 服务另行隔离，不能把 tawcroot 当作其安全边界。
- **包体**：目标 APK 300–400MB 级，首装预留 ≥1GB；基础 rootfs 与 APK 一起发布，不包含第三方 CLI；可选 CLI 由用户在 App 内点击下载（每项约 100–400MB），另计存储并提供卸载清理；16KB 页对齐、targetSdk 36、FGS 类型、App 备案/AIGC 材料按商店要求。

### 3.3 首次安装、崩溃与耗电

- 首次：解压 rootfs（临时目录 + 原子重命名 + SHA-256）→ 健康检查 → 切 active；解压期间 FGS 通知；失败保留旧槽。
- 崩溃：原生 supervisor 监控 engine/DSH；指数退避，10 分钟内连续失败 3 次改为用户可见错误；任务有 journal，恢复时只续未完成步骤，不重复删除/外发。
- 耗电：仅任务期间 FGS；空闲停 DSH；监听电池/热状态；本地模型只在充电/明确选择时运行（后续）；本地执行资源按成本标准的设备账记录。

## 4. 引擎（Rust）

### 4.1 模块

| 模块 | 职责 |
| --- | --- |
| RPC/事件 | 本机 RPC、事件订阅、幂等、版本协商；沿用 `sujinn-proto` |
| Chat/Lead | 一个长期 DSH ACP 会话；用户消息、澄清、模板选择、汇报；Lead 只读，不写文件 |
| Task | 任务生命周期、模板、步骤、attempt、暂停/取消/恢复、预算、超时 |
| Worker | 内部 AgentBackend 会话（默认 DSH ACP）；每任务一个 worker；模板工具；无用户可见 Bot |
| Service Manager | 可选 CLI 服务目录、用户确认、官方源下载、校验、许可证展示、启停/卸载；不保存或镜像第三方代码；默认关闭 |
| Template | 5 类模板的版本化 registry；输入槽、步骤、工具 allowlist、验收、预算、UI 文案 |
| Verify | 独立验收：L1 脚本、L2 rubric、L3 人工；负控制；`task.outcome` |
| Artifacts | staging/交付物、哈希、来源、保留期、回滚；原文件只读 |
| Experience | Task Playbook/SKILL、事实/偏好、状态；生命周期与注入 |
| Approval/Policy | 危险动作、路径、外网、删除/覆盖/发送；continue/deny/modify；审计 |
| Cost/Eval | usage/task.outcome 事件、价格表、任务预算、成本视图、评测模式 |
| Events/Audit | 统一事件日志；设置变更、审批决定、密钥使用（不存密钥） |

### 4.2 任务模型

- **没有用户可见的 Bot/项目/会话**。`tasks` 只有 `template_id`、意图、输入 artifact、预算、状态、outcome、成功依据；内部 `steps`/`attempts` 不显示。
- **状态**：`queued → running → verifying → awaiting_user → delivering → accepted / failed / cancelled / budget_exhausted`。`partial_success` 只用于内部/评测。
- **调度**：手机上默认 **1 个活动任务、1 个 worker**；仅模板声明“独立文件批”时允许 2 个并行；并发/内存/热上限由原生探针约束。无 DAG 多 Bot 团队。
- **重试**：瞬时错误 2–3 次退避；校验失败最多修 2 轮；同一错误两次就换方案/交人；未知外部动作不盲重试。
- **无 git/worktree**：v1 不做项目仓库、分支、合并；用 staging/版本化 artifact/回滚替代。代码项目模式留到高级版。
- **验收**：模板验收脚本不可被 worker 修改；worker 完成→engine 验收；L1 脚本优先；L2 只做软质量；L3 人工。验收失败带具体失败项回传修复；预算耗尽算失败。
- **人工**：默认不弹计划审批；只在不可逆、外发/支付、删除/覆盖、缺关键输入、低置信、重复失败、超预算时打扰。用户可“退回重做”。

**核心数据对象（概念层）**

| 对象 | 关键字段 | 作用 |
| --- | --- | --- |
| Task | id、template_id、intent、status、budget_tokens、outcome、success_basis、created_at/completed_at | 用户可见的任务；不含 project/bot |
| Attempt | task_id、step、status、model、tokens/cost、error_class | 每次执行/重试；成本归集 |
| Artifact | task_id、sha256、path、kind、bytes、source、retained | staging/交付物、来源与回滚 |
| Approval | task_id、kind、payload、status、decided_at | 危险动作/澄清/超预算 |
| Service | service_id、vendor、version、source、license、state、model_route、account_mode、workspace_root | App 内点击下载的可选 CLI 服务；默认关闭；支持网关/自有账号 |
| Experience | id、kind、status、trigger、scope、verification、source_runs、confidence、expires_at | Task Playbook/事实/失败提示 |
| Usage | call_id、task_id、attempt_id、scope、provider/model、token 桶、cost_micros、price_table | 成本账本（从网关用量入账） |
| TaskOutcome | task_id、success、success_basis、attempts、failure_class、human_min、wall_ms | 唯一成功事实源 |

### 4.3 Lead 与工具面

- Lead 是只读的长期 DSH ACP 会话；系统提示要求：一个主 Bot、任务导向、不暴露内部概念、先澄清再执行、只调用模板工具。
- **Lead 只暴露**：`task.create`（模板 + 槽位 + 文件）、`task.get/cancel`、`clarify`、`memory.search`、`memory.note`（仅候选）、`artifact.list/open`（受限）。不暴露 `bots/projects/sessions/merge`。
- **Worker 工具**：模板声明的固定工具；文件读写限制在任务 staging；路径/symlink/大小/zip 炸弹检查；删除/移动/覆盖/外发逐次确认；不提供 Bash/Terminal；Web 抓取走原生网络代理（域名 allowlist/确认）。
- **可选 CLI 服务（R2 内测）**：只在用户启用且模板声明支持时作为 Worker 后端；Lead 仍用 DSH。服务运行在专用服务槽/workspace，其原生工具（shell/文件/网络）不属于默认固定工具面；必须能通过 ACP 把工具/权限请求交给 engine，并由策略/原生审批拦截；不能禁用不必要工具或不能强制审批的服务不进目录。
- **DSH 组合**：用专用 profile 去掉 Bash/Terminal/用户插件；只载入 sujinn 插件 + `sujinn-mcp`；隔离 DSH home/session；不加载用户自己的 DSH 配置、AGENTS.md、技能和记忆。
- **模型**：Lead 用快模型；Worker 按模板复杂度；规划/验收/疑难修复可用强模型。D5 细节见 §5。

### 4.4 记忆/经验（v1）

- **经验（核心）**：Task Playbook，200–500 token；字段：适用条件、阶段、步骤（每步 check）、前置条件、AVOID（触发/警告/修复）、验收、来源、置信度、最近验证。大技能用 `SKILL.md` + 固定脚本章节，脚本只能来自内置工具注册表。
- **事实/偏好**：用户明确说出可 active；推断须确认；90–180 天复核；涉及费用/权限/外发仍确认。
- **状态**：当前任务目标、进度、待办、上下文摘要；任务结束失效；不混入经验。
- **规则**：权限/安全/风格，只由用户/产品维护；经验不能改规则。
- **生命周期**：`observed → candidate → shadow → active → retired/rejected`；任务验收通过后才抽取；候选/影子不进主流程；90 天复核；来源 run 删除级联删除/降级；冲突用版本 + supersedes，不覆盖；低置信不注入。
- **存储**：文件为真源（`$SUJINN_HOME/experience/`、`skills/`、`facts/`）；SQLite FTS5 + jieba 预分词；不先上向量/图数据库；embedding API 可选，不作为默认；旧 M5 的偏好/项目/历史/语义/情景不自动变成 active 经验，迁移为事实/归档，教训进 candidate。
- **注入**：按模板/任务族/文件类型过滤，top-k 小（facts 3–5、skill 1–2 索引）；只在任务开始、失败重试、阶段切换注入；系统提示/工具定义前缀稳定；任务内冻结记忆快照，任务后写候选；记忆 token 计入任务预算。
- **用户界面**：设置里“它学会的做法 / 记住的偏好 / 踩过的坑”，可看来源、编辑、删除；“不再提它”与“彻底删除”区分；主聊天不显示记忆管理。

## 5. Agent 与模型

### 5.1 DSH（DeepSeek Harness）

- 复用 DSH 的 ACP、工具调用、会话、压缩、MCP、技能格式；**MIT**；不使用 DSH Go 的 AGPL 代码；不运行 `dsh web`，不暴露 Web UI。
- 启动：每个 Lead/worker 启动 `dsh --profile acp --patch <sujinn 插件>`；独立进程组；session persistence 放在 sujinn 运行目录；`session/resume` 用于续接。
- **Cordis 插件**：
  - 系统提示（一个主 Bot、任务协议、禁止事项）；
  - 权限：手机无 bwrap/Landlock，DSH 的受限沙箱会 `SANDBOX_UNAVAILABLE`；不能沿用现有 `danger-full-access → approval=never` 映射。v1 采用“无沙箱语义 + 审批必须 ask + sujinn 策略引擎”，并且不加载 Bash；
  - 工具面：只暴露 sujinn MCP/固定工具；
  - 用量：**当前 DSH ACP 只上报 `used/size`（上下文占用），不报 input/output/cache/reasoning 累计用量**（本机代码已核对）；不能用它做成本。v2 的成本以云端模型网关的 usage 为准（按任务令牌查询）；BYOK/本地模型后续再加 DSH token-meter 插件。
- **需验证**：DSH 的 profile/patch 能精确移除 Bash/Terminal/WebFetch/用户技能，只保留 sujinn 工具；若不能，使用自定义 Cordis 插件隐藏/替换工具，或在 R1 前不启用消费版。
- **模型配置**：DSH 的 OpenAI 兼容 provider 指向**云模型网关**；API key 是任务级短期令牌；Base URL 和模型 alias 由 engine/App 下发。若某提供商协议不兼容，网关做适配或加一个 DSH provider 插件。
- **不使用 DSH 的记忆**：DSH 的会话压缩只用于上下文；长期经验由 sujinn 的 Experience 管理；不加载用户 DSH 记忆，避免双份记忆冲突。

### 5.2 模型访问（v1：云网关 + 任务令牌）

```
App（用户登录态在 Keystore）
  │  /v1/task-tokens（HTTPS）
  ▼
Sujinn Cloud ── 持有厂商 Key（KMS）──> DeepSeek / 通义 / 智谱 / 豆包 / Kimi
  ▲
  │  任务令牌：user、task、models、budget_tokens、TTL、purpose
  │
Engine ──（token.mint）──> App 原生令牌代理
Engine/DSH ── HTTPS model call（Bearer 任务令牌）──> Cloud 网关
Cloud 网关 ── 记录每次用量、强制预算、返回/查询 usage ──> Engine
```

- **不使用长期厂商 Key 在手机**；App 只持有用户登录态（Keystore），Engine 只拿到按任务签发的短期令牌。任务结束/超时令牌失效。
- **任务令牌**：由 App 的 `token.mint` 向云申请；Engine 不能自行扩大预算；App 按套餐和模板上限拒绝。聊天、任务、记忆整合分别有独立 purpose/token。
- **模型网关**：OpenAI 兼容（流式）；provider 适配、模型 alias、价格表、缓存/峰谷、失败回退、限流、预算、用量记录。**不存 prompt 内容**（只保留用量元数据；如因合规需内容审核，按最小化策略短期处理）。
- **成本数据**：网关每次请求记录 input/output/cache_read/cache_write/reasoning、模型、价格版本、任务令牌；Engine 查询并写 `usage.recorded`；**不再从 ACP 的 UsageUpdate 取成本**。
- **默认路径不提供 BYOK/离线**：默认用户不直接配置 API Key；技术用户后续可通过 Pro 模式 + 原生模型代理（Key 在 Keystore，不进 guest）。**例外**：可选 CLI 服务允许用户自有账号/API Key，随 R2 内测前移（§5.4），不改变默认网关路径。本地小模型只做辅助，不做主循环。
- **模型策略**：默认便宜档（DeepSeek-Flash / GLM-5.3-Flash / Qwen-Flash / Doubao Turbo 等，按 2026-12 价格与实测）；强模型只做复杂规划/验收/疑难修复；简单步骤关闭或降低 reasoning；稳定前缀、缓存、任务预算、重试上限；用户不选模型。
- **提示/缓存结构**：系统提示、工具 schema、任务模板前缀固定；记忆作为后置消息/独立块，不重排前缀；任务内冻结记忆快照；记录 cache_read/cache_write 与命中率；缓存命中率是一线成本指标。
- **成本账**：按 `eval-standard-v1.md`；云网关为现金成本权威，Engine 记录任务/成功/token 预算；价格表用于成本与账单，月度对账；不把 token 直接当用户价格。

### 5.3 多后端预留（DSH 为 v1 默认）

- 引擎通过稳定 `AgentBackend` 接口接入 Agent（能力探测、会话启动/恢复、prompt/事件流、取消、权限/工具桥、模型端点、用量、产物映射），不直接依赖 DSH 内部协议。现有 `AgentAdapter` 只有 `id/detect/start`，需升级。
- **v1 只交付 DSH**；接入其他后端不改变“一个主 Bot”的产品面。R1 第二后端 spike 用 **Qwen Code**（优先；OpenCode 备选），仅由开发者在开发机临时下载安装，不进入仓库/APK/rootfs；产品化的可选 CLI 服务见 §5.4。
- 后端准入条件：默认/内置后端需许可证允许随包分发；可选 CLI 服务需许可证/ToS 允许集成和该使用方式，由用户接受许可，且能从官方源下载（sujinn 不镜像）；工具面可通过 ACP 请求/禁用；可指向云网关并接受任务令牌，或明确声明 BYOK/自有账号；arm64、内存/磁盘可控。详见 [agent-backends-arm64](research/agent-backends-arm64.md) 和 §5.4。
- **已验证**：Codex CLI（Apache-2.0）、OpenCode（MIT）、Qwen Code（Apache-2.0）与 WorkBuddy Code CLI（原 CodeBuddy Code，2.192.0）可在本机 arm64 Ubuntu 安装并启动，两次安装合计约 1.35 GB；Codex 自带沙箱在当前环境失败，Agent 自带沙箱不能当作安全依赖。Qwen Code 有自定义 OpenAI 端点和工具裁剪参数，是 R1 第二后端首选；WorkBuddy Code CLI 有 ACP、自定义模型和工具限制，但许可证文本与包元数据不一致，需法务确认；WorkBuddy 桌面端是 GUI，不作为后端。Claude Code、Copilot 等专有客户端不作为厂商代付消费版的默认后端。
- **消费版不预装、不随包分发第三方 CLI**；用户可在 App 内按 §5.4 点击下载审核目录中的服务；不开放任意 URL/任意包；默认关闭。
- **换模型供应商不需要换 Agent 后端**：由模型网关/provider 适配解决；多后端只用于降低对单一 harness 的依赖。

### 5.4 可选 CLI 服务（App 内点击下载，不随包分发）

**定位**：用户可在“设置 → 高级 → CLI 服务”点击安装经 sujinn 审核的第三方 CLI，作为内部 Worker 的 AgentBackend；Lead 仍是 DSH，不新增用户可见 Bot/项目/会话。默认关闭；未启用时产品行为与 §5.1–5.2 完全一致。只支持 headless CLI；WorkBuddy 桌面端等 GUI 不作为后端。按 R2 内测前移（R3 视隔离/许可/ToS/商店门禁公开），首个候选 Qwen Code（Apache-2.0）；WorkBuddy Code 需许可证/ToS 确认。

**代码/分发边界**：

- sujinn 仓库、APK、基础 rootfs、镜像、CI 缓存都不含第三方 CLI 源码、二进制或压缩包；只含目录清单、我们自研的适配器、契约测试 stub。开发/测试可临时下载到被 `.gitignore` 忽略的目录，不入库。
- 云端只下发签名元数据（服务 id、厂商、支持版本、官方源 URL、校验和、许可证/ToS 链接、协议和权限清单），App 用固定公钥验签；云端不存二进制、不代理/镜像下载。
- 安装入口只在 App 的“CLI 服务”页；用户点击后才从厂商官方源下载，不支持终端、任意 URL 或本地包安装。固定版本、校验完整性、禁止 postinstall/安装脚本（无法禁用脚本的服务需单独评估）；安装到独立服务槽；无自动更新；可一键卸载并清理 token/数据。

**许可/合规**：

- 安装前展示厂商许可证/服务条款，由用户接受；sujinn 不代替用户同意。App 内点击下载只降低再分发/复制风险，**不自动解决**集成条款、ToS、商标和 Android 商店政策。
- WorkBuddy Code 当前许可证文本与包元数据不一致，未确认前不进目录；Qwen Code 为候选。Claude Code/Copilot 等专有客户端不进入默认目录。
- 动态下载并执行第三方代码可能触发应用商店审核；须在 R1/R2 评估、R3 商店预审前确认，必要时只做独立 APK/官网高级版。

**运行/权限**：

- 每服务独立服务槽（home/workspace/可写 root；优先独立服务 rootfs），只暴露任务 staging；不可见 sujinn DB、Keystore、登录态、其他服务或整块 `/sdcard`；按任务启停，资源上限，受控出口。
- 服务必须支持 ACP 或等价受控协议，能把工具调用/权限请求交给 engine；sujinn 逐次审批/策略可拦截；默认禁用不必要的原生 shell/网络工具。不能强制审批或不能拦截的服务不进目录。
- tawcroot/PRoot 没有任务级沙箱；服务槽是路径/权限隔离，不是安全边界。服务是用户信任的第三方代码。达不到隔离要求的服务只做开发验证，不进入消费版。
- 启用后，基础版的“无任意 shell”承诺不覆盖该服务的专用 workspace；这一差异必须在服务卡片、首次启用和隐私说明中明确展示。

**可见性**：

- 不新增用户可见 Bot/项目/会话，主对话不暴露后端或模型名；安装、启用/禁用、更新、卸载放在“设置 → 高级 → CLI 服务”；引擎只向用户展示服务是否可用及其数据流/成本来源。是否允许按任务选择服务，产品上待定（见 §12）。

**能力与记忆**：

- 服务清单必须声明是否支持任务上下文/经验注入、固定工具或自有工具、取消/恢复、产物回传、usage/成本回传；不支持的项不能进入主模板、不能写入主经验，也不能混用主套餐的 `success@B/CPS@B` 口径。服务自身的会话/技能/记忆与 sujinn 的经验库隔离。

**模型（两条通道，均支持）**：

- **通道 A：sujinn 云网关**（OpenAI 兼容端点 + 任务令牌）。预算、usage、评测口径与基础路径一致；服务清单需声明兼容。
- **通道 B：用户自有账号/API Key**。用户通过厂商官方登录、设备码或 API Key 授权；模型费用由用户向厂商支付；sujinn 无法强制任务预算，成本不进 CPS，任务卡需标明“外部计费”。自有账号不自动免除 sujinn 的应用订阅/本地资源规则；是否仍受 sujinn 任务额度/并发限制、是否设专门套餐，待定（§12）。
- 服务卡片必须声明可用通道；首次选择自有账号需单独确认数据流、厂商条款和计费来源。需要浏览器/设备码的登录由用户主动发起；App 不读取账号密码。凭据保存在服务槽或原生 Keystore，可撤销/卸载清理，不注入 engine。
- sujinn 的模型厂商长期 Key 不得写入 engine/guest 环境；服务自管的用户凭据与 sujinn 密钥隔离，卸载时清理。

## 6. 云端控制面（Sujinn Cloud）

| 模块 | 职责 | 数据 |
| --- | --- | --- |
| 账号/认证 | 手机号/SMS（后续微信），18+，设备会话、注销 | 手机号、设备、登录态 |
| 订阅/支付 | 微信/支付宝、订阅/任务包、发票、退款、自动续费提醒 | 订单、订阅、发票 |
| 模型网关 | provider Key（KMS）、路由、价格表、限流、token 预算、用量、审核 | 用量/账单元数据；不存文件 |
| 任务令牌 | 按任务签发/撤销短期令牌 | token 元数据（TTL、预算、用途） |
| 配置/版本 | App 版本、模型 alias、价格表、功能开关 | 配置 |
| 服务目录 | 可选 CLI 服务的签名元数据（版本、来源、校验、许可证链接、模型通道、适配器参数）；不存二进制、不代理下载 | 元数据 |
| 管理/合规 | 管理后台、AIGC 备案/标识信息、审计、告警 | 合规材料 |

- **不做**：云端执行任务、存用户文件、存聊天/任务内容（除最小合规日志）、多租户任务编排、远程控制手机、镜像或代理第三方 CLI 包。
- **技术**：Rust/Axum（MVP 一个服务，账号/计费/网关模块化；量大部分再拆网关）；PostgreSQL；Redis（限流、预算计数）；对象存储（发票/静态资源）；KMS/密钥管理；支付 SDK；SMS；部署中国内地（阿里云/腾讯云）；Docker/单区域起步；TLS、WAF、审计、告警。
- **安全/隐私**：provider Key 只在云端；网关只记录用量元数据；不训练；与模型服务商签“不训练/最小保留”；用户可查/删除账号；日志按适用法规保留；不接境外 SaaS/SDK。
- **模型网关与成本**：按任务令牌的 token 预算硬限制；按模型 alias 路由；价格表版本化；支持任务/用户/模型/缓存/峰谷；账单与用量 API 对账；开发/评测网关同协议。

## 7. 安全与信任边界

| 边界 | 信任/威胁 | 控制 |
| --- | --- | --- |
| 云端 | 账号/支付/模型网关 | TLS、密钥 KMS、最小数据、审计、租户隔离 |
| Android App | 用户数据、Keystore、登录态 | App UID/SELinux、FBE、最小权限、不默认全盘 |
| guest | tawcroot/PRoot 同 UID；不是沙箱 | 默认固定工具/无任意 shell；可选 CLI 在独立服务槽、默认关闭、ACP 审批；sujinn 长期密钥不进 guest |
| 可选 CLI 服务（用户自装） | 第三方代码、可能带 shell/自有云、绕过固定工具 | 不入库/不镜像；官方源+用户下载+许可接受；审核目录+版本锁定+完整性校验；独立服务槽/workspace；ACP 审批；默认关闭 |
| 模型提供方 | prompt 外发 | 最小片段、预览/同意、供应商 DPA、不训练、境内 |
| 网络 | 外发/抓取 | 任务令牌、域名 allowlist/确认、无任意外网工具；网络代理由原生控制（后续可加强） |
| 文件 | 删除/覆盖/越权/提示注入 | 原文件只读、staging、`..`/symlink/zip bomb 检查、删除/外发逐次确认 |
| 供应链/许可 | 依赖/运行时/可选 CLI 服务 | 基础包固定版本/SBOM/签名/不下载可执行代码；可选 CLI 只从审核目录、官方源由用户下载，版本锁定/校验/许可确认；许可证与 ToS 审计 |

- **tawcroot/PRoot 不是安全边界**；默认消费版不允许模型生成并执行任意代码。可选 CLI 服务是用户显式安装的第三方代码，可能使用自己的 shell；它在专用服务槽和 workspace 内运行并需显式授权，**路径隔离不是沙箱**，隔离不达标不进目录。更强隔离/代码能力（伴侣 APK/独立 UID/AVF）按可选 CLI 公开门禁前移评估，不能把 R2 内测视为该门禁通过。
- **sujinn 长期密钥只在云端/原生 Keystore**；任务令牌短期、按任务、按预算；本地 RPC token 只在本机；guest 内可读的东西按“任务数据”威胁模型处理。可选 CLI 的用户凭据留在服务槽或原生 Keystore，不注入 engine 环境；卸载时清理。
- **审批**：删除/覆盖/批量移动/改名、发送/发布/分享/上传、下单/支付/订阅、登录/授权、上传含证件/合同/客户文件、首次连接邮箱/日历/通讯录、安装/更新/启用外部 CLI/技能/脚本、服务内 shell/网络访问、超预算/不可逆。默认不逐步审批。
- **提示注入**：文件/网页/记忆视为不可信数据；不得覆盖规则/权限；工具调用前校验；记忆写入前扫描；规则只能人写。
- **许可证**：DSH MIT；tawcroot 源码 MIT（完整 TAWC APK 因 `termux-extrakeys` 为 GPL-3.0，本仓库只编译 tawcroot）；PRoot 许可证需逐个核对；**sujinn 根 `LICENSE` 已切换为 AGPL-3.0-only（2026-12-30）**。客户端 + 引擎以 AGPL-3.0 开源，云端控制面按闭源规划；tawcroot 的 MIT 与 AGPL-3.0 相容，完整 TAWC/PRoot 的组合与再分发仍需法务确认。**这是首个上线门禁。** 可选 CLI 不随包分发，由用户从官方源下载并接受厂商许可；这降低再分发风险，但不自动解决集成条款、ToS、商标和商店政策；WorkBuddy Code 许可证口径未确认前不进目录。

## 8. 隐私与合规

- 默认不做：广告/画像 SDK、通讯录/短信/位置、无障碍/读屏、后台麦克风/相机、全盘存储、跨 App 自动化、情感陪伴/拟人化人格。建议 18+。
- 数据流：本地文件 → 任务所需最小片段（可预览/可取消）→ 模型网关 → 模型供应商；云端不存文件；模型网关只记用量元数据；用户可删除本地任务/记忆/账号。启用可选 CLI 服务时，数据还可能直接流向该厂商或用户自有账号；上述最小片段/不存文件承诺不自动覆盖该路径。
- 可选 CLI 服务必须披露厂商、数据流、日志/训练条款、服务器地域和第三方 SDK；默认关闭；首次启用需单独同意；卸载清理其 token/缓存；其数据处理不在 sujinn 的隐私承诺范围内。
- App 备案；生成式 AI 登记/备案（调用已备案模型按属地要求）；模型名称/备案号展示；AI 生成合成内容标识（含导出文件，按标识办法；可选 CLI 输出同样需要覆盖）；用户协议/隐私政策；自动化决策/PIA；数据出境（优先境内模型，避免境外）；未成年人；自动续费；应用商店 AI 材料与动态下载政策。
- AI 标识由 App/引擎在输出与导出时落实；无标识导出仅按法规由用户主动申请并留日志（≥6 个月）；具体范围由律师确认。
- 信任设计：少权限、可回滚、可验收、少打扰；不宣传“数据不出手机”（模型在云端）；不宣传“本地免费/绿色”；不承诺“全自动/100% 成功”。

## 9. 评测与成本

- **先评测算总账**：先做 `sujinn-eval` + 5 模板 + 固定工具 + 40+8 任务（4–5 类），四臂（无记忆/经验记忆/等预算多重试/选择性注入），40×8（可检出约 11pp）；要 10pp 用 50×8。指标、日志、价格表、统计、门槛按 `eval-standard-v1.md`。
- **成本账**：`usage.recorded`（每次模型/工具/记忆/评测调用）+ `task.outcome`（每次任务终态）；`product / memory_build / eval` 分开；`success@B` + `CPS@B`；设备资源另账；云端网关用量与本地账本月度对账。
- **本机评测**：Eval 先在开发机 Linux 上跑（引擎/DSH/模板/工具/模型网关同生产）；手机专项（电量/后台/更新/兼容）再跑真机。
- **可选 CLI 服务单列**：不混入基础版 `success@B/CPS@B`；走 sujinn 网关的按同一 usage 口径单列，使用自有账号/外部计费的标明外部成本、不承诺预算可控；按服务/版本维护独立兼容性和任务结果。真实 CLI 只由开发机或 App 内用户显式下载，CI 用 stub，代码不入库。
- **观测**：本地事件日志；OTel GenAI 兼容字段；可选 Langfuse 自托管在开发机；生产不接境外 SaaS；崩溃/诊断默认关闭、用户主动导出。
- **禁止**：只报成功率不报成本；只统计成功样本；用同一任务建记忆再评；只挑 seed；只报 token 不报缓存/重试；把 ACP 的上下文占用 `used` 当总 token。

## 10. 技术栈与目录

### 10.1 技术栈（选择）

| 层 | 选择 | 理由/替代 |
| --- | --- | --- |
| Android App | Kotlin 2.x + Jetpack Compose + Material 3；Coroutines/Flow；kotlinx.serialization；OkHttp；DataStore；Android Keystore；SAF；FGS；WorkManager；可选 Hilt | Android 原生对 Keystore/SAF/FGS/权限/热/通知最稳；Flutter 可跨平台但深平台集成与团队栈不优先 |
| 设备目标 | arm64-v8a；minSdk 29（Android 10，建议 6GB+；4GB 为受限模式）；targetSdk 36；16KB 对齐 | 兼顾国内存量；target 36 为 2026-08 后 Play/商店要求；需真机验证 |
| 本地运行时 | tawcroot（首选）+ PRoot（老设备兜底）；AVF 后续可选 | 本机 DSH Go 已用 tawcroot；PRoot 在 Android 17 有兼容问题 |
| Guest rootfs | Ubuntu 24.04 minimal；Node 24.22.3；Python 3.12；固定工具集；无 apt、无全局 npm；可选 CLI 安装到独立服务槽 | 与 DSH 运行环境一致；基础包不含第三方 CLI；体积/稳定性需测 |
| 引擎 | Rust（Tokio、Axum、rusqlite bundled+FTS5、serde、tracing、agent-client-protocol、rmcp、reqwest、clap）；`aarch64-unknown-linux-gnu` | 复用现有 sujinn；性能/内存适合手机；Node 引擎无优势 |
| Agent harness | DSH（MIT）ACP，默认；可选 CLI 服务通过 AgentBackend 适配，由用户在 App 内下载 | 已有手机运行验证；自研循环成本高；不复制 DSH Go（AGPL）；第三方 CLI 不入库 |
| 可选 CLI 服务 | 签名服务目录（仅元数据）+ Service Manager + 官方 npm/厂商 release 用户下载；ACP 适配器 | 不给用户预装/镜像第三方代码；许可证与 ToS 逐项审核；默认关闭 |
| 模型访问 | 云模型网关（OpenAI 兼容）+ 任务令牌；厂商 Key 在云 | 默认路径不要求 API Key；避免长期 Key 入 guest；可选 CLI 自有账号另列（见 §5.4） |
| 云控制面 | Rust/Axum + PostgreSQL + Redis + 对象存储；微信/支付宝；SMS；中国内地 | 复用 Rust 栈；MVP 单服务；不引入 K8s/Kafka |
| 本地存储 | SQLite WAL + FTS5（jieba-rs）；文件（YAML/Markdown/SKILL.md）；content-addressed artifacts；JSONL/事件表 | 文件优先、可读、可审计；不先上向量/图 DB |
| 文件/文档库 | Python：pypdf/pdfplumber/pypdfium2、python-docx/openpyxl/python-pptx、pandas、Pillow；RapidOCR/ONNX（可选 OCR） | 许可清晰；首版不做旧版 Office/复杂 WPS；OCR 单独评测 |
| 评测 | `sujinn-eval`（Rust）+ Python 验收脚本 + 任务 fixtures；开发机；可选 Langfuse | 与生产同引擎；不把评测塞进发布 APK |
| 构建/分发 | Gradle/AGP；Cargo（cross/zigbuild 或 CI Docker）；mmdebstrap rootfs；CI；SBOM；签名；国内 Android 商店 + 官网 APK（iOS 后续） | 一次性构建/升级/预审；16KB/许可/证书 |
| 许可证 | DSH MIT；tawcroot 源码 MIT（完整 TAWC APK 因 `termux-extrakeys` 为 GPL-3.0）；Node/Python 各库；**sujinn 客户端+引擎 AGPL-3.0-only（已定）+ 云端闭源** | tawcroot 组合风险较低；完整 TAWC/PRoot 与再分发仍需法务确认 |

### 10.2 仓库结构（提议）

```
sujinn/
  crates/
    sujinn-proto/        RPC/事件/版本（保留，去 bots/projects 概念）
    sujinn-core/         存储、事件、记忆、设置、审批、成本、任务（重构）
    sujinn-adapters/     AgentBackend 接口、DSH ACP、其他后端适配、云网关客户端、stub（重构）
    sujinn-engine/       RPC/Lead/Task/Template/Verify/Worker（由 server 改）
    sujinn-gateway/      R0 开发模型网关（OpenAI 兼容 mock/proxy、SSE、用量账本）
    sujinn-mcp/          Lead/worker 的受限工具
    sujinn-eval/         评测 runner/report
    sujinn-cli/          开发/运维/评测 CLI
  apps/android/          Kotlin/Compose
  runtime/               rootfs 构建、tawcroot 集成、版本槽、Python 文档工具、字体与依赖
  cloud/                 Rust 控制面/模型网关
  services/              可选 CLI 服务目录清单、适配器配置、许可证链接（禁止第三方 CLI 代码/二进制）
  templates/             5 类任务模板 JSON（输入槽/步骤/工具 allowlist/验收/预算/UI）
  eval/                  任务集、验收脚本、fixtures
  web/                   仅开发/调试看板（不随 App 发布）
  docs/
```

**从 v1 保留**：RPC/事件日志/SQLite、ACP 适配器、DSH launch 插件、MCP、审批策略、settings/audit、部分记忆存储/测试。
**从 v1 移除/降级**：Web 消费端、配对/多设备认证、项目/Bot/worktree 用户面、多 Bot 团队规划、plan/step 审批默认、六层聊天记忆自动整合。旧代码可留作 legacy/feature flag，不进入产品路径。任务预算按 2026-12-29 决定统一为总 token。
**数据迁移**：旧偏好/项目事实 → facts；历史/语义/情景 → 归档或 facts；旧教训 → candidate；旧任务 → 归档；不把旧聊天整合结果直接变成 active 经验。
**第三方 CLI 边界**：`services/` 和服务目录只放元数据、适配器配置与许可证/ToS 链接；禁止提交第三方 CLI 源码、二进制、压缩包或其 npm 包；CI 检查。开发和兼容性测试可临时安装到 `.gitignore` 目录，测试跑完清理。

### 10.3 关键取舍（为什么不是其他方案）

- **不是 Flutter/React Native**：首版 Android-only，且深度依赖 Keystore、SAF、FGS、通知、权限、热/电量、LocalSocket；原生 Kotlin 风险最低。跨端可留到 iOS 阶段再评估（届时可共享 Rust 引擎，不共享 UI）。
- **不是 WebView/网页壳**：UI 需要原生审批、文件选择、FGS、通知；WebView 只是外壳，仍要写原生层，反而多一层。
- **不是 Node/TypeScript 引擎**：现有 sujinn 是 Rust（存储、事件、ACP、策略、测试都在）；手机内存/性能也更好。Node 只保留给 DSH 及用户下载的 CLI 服务。
- **不是云端执行**：用户要本地文件、本地记忆、隐私、离线可控；云只做模型和账号。代价是手机后台/性能/包体，这些用 tawcroot + FGS + 固定工具解决。
- **不是本地小模型主循环**：公开数据 2B/4B 在长程工具任务上远不够（0%/5.9%）；本地只做辅助。模型走云网关，v1 不承诺离线。
- **不是向量库/图数据库/托管记忆 SaaS**：首版文件 + FTS5 足够；数据不出机、成本低、可审计。需要时再加 embedding/vec。
- **默认不是任意 shell/任意生成代码**：tawcroot 没有任务级沙箱；默认路径用固定工具 + 审批。可选 CLI 服务是用户显式下载的第三方代码，在专用服务槽运行，可能带自己的 shell；默认关闭、需授权，路径隔离不是沙箱；隔离不达标不进消费版。更强隔离（伴侣 APK/独立 UID/AVF）按可选 CLI 公开门禁前移评估，另做安全设计。
- **不是多 Bot 团队**：5/6 多 Agent 配置平均准确率低于单 Agent，成本高；只在独立并行文件批处理/独立审查内部使用。
- **不是 DSH 单点绑定**：v1 只用 DSH，但引擎通过 `AgentBackend` 接口接入；Codex、OpenCode、Qwen Code、WorkBuddy Code CLI 已实测可在本机 arm64 Linux 安装启动，Gemini/Goose 等也有 arm64 构建，未来按许可证、工具面、网关和体积审核后，由用户从官方源下载。消费版不预装/不镜像第三方 CLI；换模型供应商走网关，不需要换 Agent。
- **不是把第三方 CLI 放进自己的仓库/APK/rootfs**：只保留我们自研的目录、安装器、适配器和契约测试；第三方代码由用户主动下载并自行接受许可证。这样降低再分发/许可证风险，但不自动解决集成条款、ToS 和商店政策。
- **不是 DSH Go 套壳**：DSH Go 是 AGPL、概念多、面向技术用户；sujinn 复用 DSH（MIT）作为 harness，不复制 DSH Go 的实现，也不继承其 UI/概念。

## 11. 里程碑（评测先行）

| 阶段 | 内容 | 通过条件 |
| --- | --- | --- |
| R0（先做） | `sujinn-eval`、5 模板、固定工具、成本账本、DSH ACP、开发网关、40+8 任务、四臂 | 评测报告按标准产出；确认 B/CPS 关系；决策继续/调整 |
| R1 | 手机运行时 spike：tawcroot + targetSdk 36 + engine + DSH ACP + 本机 IPC + 令牌代理 + SAF + FGS；Service Manager/独立服务槽最小验证；Qwen Code 第二后端接入 spike（开发者临时下载，不随包；OpenCode 备选） | 真机冷启动/文件任务/FGS/密钥/安全验证通过；DSH 能精确裁剪工具面并可审批；后端抽象能接住第二后端；仓库/包内无第三方 CLI 代码；服务槽/下载校验链路可行 |
| R2 | 原生 App 单对话/任务卡/审批/交付；云账号/订阅/模型网关；内部 beta；**可选 CLI 服务 alpha**（App 内点击下载、自有账号/网关双通道、Qwen Code、Worker-only、高级开关、仅内测） | 10 分钟内完成首个任务；无严重安全/合规问题；alpha 可启停、可卸载；自有账号登录/切换与数据流披露验证通过 |
| R3 | OCR/旧文档/定时任务；记忆上线；真机设备矩阵；商店预审（含动态下载政策）；合规材料；**可选 CLI 服务公开**（通过隔离/许可/ToS/商店门禁） | 目标用户测试 + 商店/法务通过；可选 CLI 公开门禁通过，否则继续内测/官网高级版 |
| R4 | B 端/工作手机、通用 BYOK/离线、强隔离（伴侣 APK/AVF）、更多服务 | 单独评估；隔离、许可、ToS、商店政策不达标不上线 |

**先评测**：R0 不依赖手机和 App；在开发机用同一引擎/DSH/模板/工具/模型协议跑。评测通过前不投入大规模 UI/商业开发。

## 12. 待确认（需要你决定）

**已确认（2026-12-28）**：可选 CLI 采用 App 内点击下载；允许用户自有账号；可选 CLI 服务线从 R4 前移到 R2 内测（R3 视隔离/许可/ToS/商店门禁公开）。以下为未决项。

1. **云控制面 + 模型网关**：接受吗？C 端订阅、无 API Key 配置、按任务预算都依赖它；执行/文件/记忆仍在手机。若不接受，只能做 BYOK/技术用户版，商业模型不同。
2. **许可证（2026-12-30 已部分确定）**：客户端+引擎已采用 AGPL-3.0-only（仓库根 `LICENSE` 已切换），云端控制面按闭源规划；tawcroot 源码 MIT（只编译它），完整 TAWC APK 的 GPL-3.0 来自 `termux-extrakeys`；PRoot 许可证与云端/商业条款仍需法务确认。
3. **消费版工具边界**：是否接受“默认路径固定工具 + 无任意 shell/无模型生成可执行代码；可选 CLI 服务单独授权、默认关闭、在服务槽运行”？可选 CLI 可能带自己的 shell，这会把风险从默认路径移到用户自装服务；是否可接受，还是等强隔离后再开放？
4. **目标与范围**：Android 10+/arm64/6GB 推荐；首版 5 类任务中 OCR/旧文档/定时任务是否都进 v1；目标人群先办公/自由职业者还是小 B/工作手机。
5. **通用 BYOK/离线**：可选 CLI 的自有账号已允许；但默认 DSH/主流程的 BYOK 和离线是否必须 v1？若是，需要原生模型代理 + 本地价格表/usage 桥，范围更大。
6. **评测资源**：已用真实模型 `deepseek/deepseek-v4.1-flash-1214`（胜算云测试令牌）完成 R0 开发校准和 40+8 四臂 K=8；当前 40+8 任务仍主要是合成夹具，仍需真实脱敏用户任务/验收样本、正式供应商账单对账和独立 harm 审计。
7. **R4 提前的范围**：目前把可选 CLI 服务（含自有账号）前移到 R2 内测、R3 视门禁公开；B 端/工作手机、通用 BYOK/离线、强隔离仍在 R4。是否也要把这些能力整体前移？
8. **可选 CLI 公开版隔离基线**：服务槽 + ACP 审批是否足够作为公开基线，还是必须伴侣 APK/独立 UID/AVF 强隔离？R3 公开前必须决定。
9. **自有账号的计费**：允许自有账号后，仍待定：是否仍要求 sujinn 订阅/任务额度？外部模型费用只展示、不计入 CPS 是否可接受？是否限 Pro/高级档？
10. **首批服务目录**：Qwen Code 优先；WorkBuddy Code 需许可证/ToS 确认；是否把 Codex/OpenCode 列入？

## 13. 参考

- [deep-00 综合](research/deep-00-synthesis.md)、[deep-04 中国市场](research/deep-04-china-market.md)、[deep-07 手机运行时](research/deep-07-mobile-runtime.md)、[deep-08 信任与合规](research/deep-08-trust-compliance.md)
- [任务成本评估标准 v1](eval-standard-v1.md)
- [设计 v1](design-v1.md)（历史）
- [ARM Linux 的其他 Agent 后端验证记录](research/agent-backends-arm64.md)
- 成本调研：[academic](research/cost-eval-academic.md)、[observability](research/cost-eval-observability.md)、[pricing](research/cost-eval-pricing.md)、[china](research/cost-eval-china.md)、[device](research/cost-eval-device.md)
- 代码事实：`crates/sujinn-adapters/src/dsh.rs`（ACP 用量）、`crates/sujinn-server/src/lead.rs`（Usage 丢弃）、`crates/sujinn-adapters/src/launch.rs`（权限映射）、`crates/sujinn-server/src/policy.rs`（命令前缀）、`crates/sujinn-core/src/secrets.rs`（环境注入）。
