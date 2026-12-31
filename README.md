# sujinn

> **v2 方向（2026-12-28）**：Android 手机里的单主 Bot 任务助理；执行和文件留在手机，云端只做账号/订阅/模型网关。新架构见 [docs/design-v2.md](docs/design-v2.md)，任务成本标准见 [docs/eval-standard-v1.md](docs/eval-standard-v1.md)。下面 M0–M6 是 v1（多 Bot 服务器）的历史实现。

**v2 R0 进展（2026-12-28）**：已加入成本事件 schema/价格表、`sujinn-eval`（任务集、四臂、runner、报告、`run` 命令）、`sujinn-engine` 模板 registry 和 5 类模板，以及文件类固定工具（list/read/write/copy/move/delete/hash/validate/dedupe + Markdown 读写，含路径、符号链接和大小限制）和 Python 文档工具（CSV/XLSX/DOCX/PPTX 读写、PDF 读取/写入/合并/渲染；PDF 写入使用随包的 Noto Sans SC，支持中文；`document.convert` 做文本/表格级转换，复杂版式和公式会丢失；`ocr.rapid` 使用本地 RapidOCR/ONNX，返回文字、置信度和坐标；`archive.create` 安全打包 staging 内文件/目录为 ZIP）。Python 依赖见 `runtime/python/requirements-tools.txt`。已加入开发网关 `sujinn-gateway`（OpenAI 兼容 mock/upstream proxy、SSE、按 Bearer token 的 SQLite 用量账本），并已通过 `DshProviderConfig` 为 DSH 注入自定义 provider 路由；手动集成测试（ignored）验证 DSH ACP 能调用该网关并产生用量。`DshEvalBackend` 已可执行任务、读取网关用量、按价格表计算成本，并通过独立的 `AcceptanceVerifier` 决定成功。新增 `sujinn-tools-mcp`（固定工具 MCP stdio 服务器）和 DSH 原生工具禁用（Worker 固定工具面），手动集成测试已验证 DSH 通过 `mcp__sujinn-tools__file_write` 写文件。已生成 R0 任务集：40 个主任务 + 8 个边界任务，48 套合成夹具和独立 Python 验收脚本，自检全部通过；另生成 20 个与测试集实例隔离的开发/调参任务（5 族各 4，自检通过）；预算已按 20 个开发任务 A 臂 P90×1.5 统一校准为 9200 micros。`sujinn-eval run` 已能用 mock 网关跑通真实任务并流式写入 runs.jsonl/report.json/meta.json；报告已有任务级 bootstrap 95% CI、预算曲线、模型成本分项和臂间置换检验。四臂后端行为已实现：B 同族 top-k 注入、D 触发词选择性注入、C 最多 4 次新会话且共享预算，记录 attempts/retry_rate，并用可控 stub 测试；已用真实模型 deepseek/deepseek-v4.1-flash-1214 完成 20 个开发任务 A 臂预算校准（B=9200 micros）和 B 臂经验验证并冻结经验库；40+8 K=8 正式四臂运行已完成（1536 次真实模型运行，本地模型成本约 ¥15.20）：A/B/C/D 的 success@B 分别为 65.9%/60.9%/66.4%/63.3%，主集上无显著记忆收益，当前经验库不进入产品默认；结果、敏感性和限制见 [最终报告](eval/reports/r0-2026-12-28-deepseek-v4.1-flash-1214/README.md)。Web 固定工具已实现本地 allowlist/HTTPS/私网拦截/重定向复检/大小上限和可配置搜索端点（`docs/web-tools.md`）；Android 原生网络代理与审计尚未接入。可选 CLI 服务线已开始：`sujinn-services` 实现签名目录验签、官方源 HTTPS 下载、SHA-256/大小校验、拒绝链接/路径穿越的解包、独立服务槽、许可证接受记录和卸载；已加入公开版门禁硬开关（强隔离/许可-ToS/商店三项评审 + 条目 `public_eligible`）和下载进度/取消；尚未接入 App UI、真实目录密钥、ACP 适配器和实际评审材料。

**v2 R0.1 / R1 引擎级进展（2026-12-29）**：用户决定 R0.1 预算不再精确到价格，改为**总 token**（`tokens.total`）为主预算、缓存命中率单列。dev-20 A 臂校准得到 `B_tokens=40305`（P90 26870×1.5），dev A 缓存命中率 0.9434；新增 token 候选任务集 `eval/suites/r0.1-token-candidate.json`（在审计修订基础上，修 rs02/receipt/bd04，仍不是独立 holdout）和协议 `docs/r0.1-protocol.md`。报告新增 token 预算成功/CI、tokens/success、token 预算曲线与配对比较、总 token/分位/五桶；价格/成本字段降级为诊断，不再做峰谷覆盖校准。网关新增本地任务令牌签发/查询/撤销与累计 token 预算拒绝（402），引擎 `TaskBudget`/`AttemptLease` 和 5 个模板的任务预算统一为 `budget_tokens`，支持 C 臂剩余预算轮换；详见 `docs/task-token-contract.md`。真实 DSH 负向集成测试已验证：模型返回 `bash` 调用时得到 failed 工具结果且命令未执行；`tool-web`/`web-fetch-http` 禁用由 patch 单测覆盖，尚未做真实外网负向测试。R0 的 token 后验诊断（仅供对比，不替代预注册）：A/B/C/D token success@B 为 89.3%/91.9%/88.8%/90.9%，A−B 仍不显著，缓存命中率 95.3–95.9%。独立 holdout、ARM64 adb、tawcroot 启动包以及许可证/云控制面决定仍待办。

**v2 R1 Android 工具链进展（2026-12-29）**：本机已安装 OpenJDK 17、Gradle 9.9.4 和 Android SDK（cmdline-tools 24.0、platform-tools 37.0.3、platforms android-36/37.2、build-tools 36.0.0/37.0.0），并按用户授权接受全部 SDK 许可证。已创建 `apps/android` 最小 Kotlin + Compose 工程（`compileSdk 37.2`、`targetSdk 36`、`minSdk 29`、AGP 9.5.3、Compose BOM 2026.12.00），用 AGP 从 Google Maven 解析的 `linux_arm64` aapt2 成功编译出 `app-debug.apk`（约 32MB，com.sujinn.app，v2 debug 签名）；**用户已在本机真机手动安装并启动成功**。官方 SDK 的 Linux `adb` 和 build-tools 原生二进制仍是 x86_64；自动化安装/调试仍需 ARM64 `adb`，app 目前只是工具链烟测，不含 tawcroot、ACP/IPC、SAF/FGS 或业务 UI。

**v2 R1 手机内开发进展（2026-12-30）**：已安装 Ubuntu ARM64 `adb` 34.0.4；官方 Linux ARM64 NDK 目前只有 `ndk;31.0.16996043`（r31-beta1），已用它编译出 tawcroot 生产二进制（118,416 字节，aarch64 静态 ET_EXEC，固定入口基址 `0x2000000000`）。App 新增 `libtawcroot.so` 和两个自有 guest 测试程序（`/bin/hello`、`/bin/hold`），最小 smoke 界面可运行 hello、启动常驻 guest 并停止；APK 已构建成功（约 32MB），**用户已安装并报告 App 正常工作（2026-12-30）**。许可证事实更正：tawc 源码是 MIT，完整 TAWC APK 才因打包 `termux-extrakeys` 为 GPL-3.0；本仓库只编译 tawcroot，已加入 MIT 通知。手机内开发经验与未来产品能力映射见 [docs/mobile-android-dev.md](docs/mobile-android-dev.md)。

**v2 R1 手机内验证（2026-12-31）**：无线调试配对/连接成功（Xiaomi 15，Android 17）；用 ARM64 `adb` 覆盖安装当前 `0.2.3`（versionCode 5），`adb install -r`、`adb logcat`、`adb shell am start`、`uiautomator dump` 均可用。因为该机 `adb shell input tap` 被 `INJECT_EVENTS` 拦截，App 增加仅供调试的 `autorun_hello`/`autorun_hold` intent extra；自动验证结果：hello 输出 `guest boot ok: tawcroot works` 且 `exit=0`，hold 停止退出码 143，无崩溃；修复了停止时 `InterruptedIOException` 被误报为启动失败的问题。完整记录见 [docs/mobile-android-dev.md](docs/mobile-android-dev.md)。

**v2 R1-A 阶段门禁（2026-12-31）：Engine boot PASS**：App 通过 tawcroot 启动 Ubuntu 24.04.5 arm64 rootfs，guest 内 `sujinnd`（`--lead stub`）就绪并输出 `sujinnd_ready`；App 界面显示 `engine 就绪`。经 `adb forward` 验证 `/api/health`（`status=ok`）和 `/api/ready`（`ready`）均返回 200，真机进程列表可见 `sujinnd`，无崩溃。R1-A 阶段 rootfs 经 adb 推入 App 私有目录（当时约 43MB tar、解包约 142MB，含 `sujinn-mcp`；R1-B2 后约 273MB tar/872MB），`runtime/rootfs/verify-engine.sh` 可重复门禁。验收标准、证据与下一阶段见 [docs/r1-engine-boot-gate.md](docs/r1-engine-boot-gate.md)。

**v2 R1-B1 阶段门禁（2026-12-31）：DSH ACP + 本地 mock 网关 PASS**：App `0.4.0` 启动含 Node 24.22.3、DSH 0.3.0-rc.2 和 ACP profile 的 Ubuntu rootfs；engine 日志确认 DSH provider 配置和 `lead backend: dsh version=Some("0.3.0-rc.2")`。经 adb forward 用 `sujinn` CLI 发送聊天，DSH ACP 经本地 mock 网关返回 `sujinn dev gateway mock reply`，`sujinn-mcp` 被启动，无崩溃，未使用真实模型 API key。当前通过开发期 wrapper 启动本地网关并写入 dummy key，产品必须替换为云端网关/任务令牌；固定工具/MCP 任务闭环、预算、FGS/SAF 与 rootfs 打包仍待办。验收标准与证据见 [docs/r1-dsh-acp-gate.md](docs/r1-dsh-acp-gate.md)。

**v2 R1-B2 阶段门禁（2026-12-31）：固定工具任务 + 任务令牌预算 + App 任务面板 PASS**：engine 默认对 DSH 启用固定工具，Worker 挂载 `sujinn-tools-mcp`（`--root` 指向任务工作区），Lead 挂 `sujinn-mcp`。新增本地 token broker：gateway 以 `--require-task-tokens` 运行，启动时为 Lead 签发任务令牌、每次 Worker 尝试按任务剩余预算签发短期令牌并注入 `SUJINN_GATEWAY_KEY`，结束后结算 `attempts.tokens` 并撤销；任务预算耗尽会暂停任务。宿主与真机验证：Worker 通过 `mcp__sujinn-tools__file_write` 写 `done.txt`，任务 `awaiting_review` → 验收 → `done`；真机 App `0.5.4` 任务面板自动创建/审批计划/验收并显示交付物，网关 token 结算 5706；预算=1 时任务 paused、子任务 interrupted。rootfs 增加 git（任务工作区探测依赖）；App 增加 `INTERNET` 权限以连接本机 engine。rootfs wrapper 仍为开发期 mock 网关，生产必须替换为云端网关/任务令牌。门禁见 [docs/r1-worker-task-gate.md](docs/r1-worker-task-gate.md)。

多 Bot 智能体软件。用户只面对一个聊天窗口；主 Bot 规划任务、按需组建 Bot 团队并汇总结果。

- 设计文档：[docs/design-v1.md](docs/design-v1.md)
- 下一阶段计划：[docs/r0-to-r1-plan.md](docs/r0-to-r1-plan.md)
- 代码复用与来源：[CREDITS.md](CREDITS.md)、[docs/reuse-map.md](docs/reuse-map.md)
- 上游调研报告：[docs/research/](docs/research/)

## 当前状态

M0（骨架）已完成：RPC、事件日志、健康检查、stub 主 Bot、`sujinn` 命令行。

M1 已完成：配对与认证；DSH 的 ACP 适配器（每次启动用 Cordis patch 注入系统提示和沙箱模式）；Lead 会话（长期会话、`session/resume` 续接、回复经事件推送）；浏览器聊天页。

M2 已完成：`sujinn-mcp` 给主 Bot 提供编排工具（建 Bot、建任务、验收/返工）；服务端编排器按依赖和单写者规则自动派发子任务，跑完唤醒主 Bot；子任务的结果、会话 id 落库，可以续接返工。

M3 已完成：任务计划按复杂度（trivial / simple / moderate / complex）校验团队和子任务规模；暂停、恢复、取消任务；失败自动重试（上限可配）；服务重启后把运行中的子任务标为中断；主 Bot 的系统事件按 2 秒防抖合并；浏览器聊天页加了任务看板（任务卡、子任务状态、spec、失败原因、运行中 worker 的文本）；命令行加了 `sujinn tasks`。

M4 已完成：git 仓库项目的每个任务在独立 worktree 和分支里执行。主 Bot 可以在任务完成后看 diff、让用户选择合并到 base 分支、保留分支或丢弃；冲突时任务暂停并保留 worktree。支持 `projects.*` 项目和 `tasks.diff` / `tasks.merge`；任务看板显示分支和改动；worktree 支持共享软链目录和复制的被忽略文件。

M5 已完成：六层记忆——偏好（`preferences.md`）、项目（`projects.md`）、近期历史（`history/*.md`）、语义事实、情景片段和教训。语义/情景/教训存 SQLite（迁移 7），写入前做提示注入筛查；检索支持关键词回退、向量混合检索、情景衰减和 MMR，以及 jieba 预分词的 FTS5。每 30 条用户消息和空闲 3 小时各触发一次整合（一次 DSH 无头调用，要求 JSON），首轮/子任务开始/每轮增量注入记忆。新增 `memory.*` RPC、MCP 工具和 `sujinn memory` 命令。

M6 已完成：设置（`settings.get/set`，带审计和 `settings.changed`）、审计列表、密钥状态和 `sujinnd secret`、后端状态；审批系统（任务计划、step 子任务、危险合并/丢弃、权限请求）和权限策略（读类放行、工作区路径限制、命令允许/拒绝列表、审批超时）；token 预算、停滞告警/中止；Web 待审批卡片；systemd 单元和 Dockerfile。默认审批策略是 `plan`：新任务先停在 `draft`，用户确认后才开始。

## 构建与运行

需要 Rust 工具链和 C 编译器（rusqlite 内置 SQLite）。

```bash
cargo build
cargo test

# 服务端：数据目录默认 ~/.sujinn，可用 SUJINN_HOME 或 --home 指定
cargo run -p sujinn-server -- serve

# 客户端
cargo run -p sujinn-cli -- status
cargo run -p sujinn-cli -- send "你好"
cargo run -p sujinn-cli -- watch
cargo run -p sujinn-cli -- tasks list
cargo run -p sujinn-cli -- projects list
# 对一个 git 任务查看改动，再由用户决定合并 / 保留分支 / 丢弃
cargo run -p sujinn-cli -- tasks diff <task-id>
cargo run -p sujinn-cli -- tasks merge <task-id> --action merge

# 记忆：查看、召回、写入、教训、遗忘、手动整合
cargo run -p sujinn-cli -- memory list
cargo run -p sujinn-cli -- memory recall "回复风格"
cargo run -p sujinn-cli -- memory write pref.reply_style "短回复"
cargo run -p sujinn-cli -- memory lesson "回答先给结论" --negative "不要先铺垫" --category preference
cargo run -p sujinn-cli -- memory forget --query "回复风格"
cargo run -p sujinn-cli -- memory consolidate

# 设置、审批、审计和密钥状态
cargo run -p sujinn-cli -- settings list
cargo run -p sujinn-cli -- settings set approval.policy auto
cargo run -p sujinn-cli -- approvals list --status pending
cargo run -p sujinn-cli -- approvals resolve <approval-id> approve
cargo run -p sujinn-cli -- audit list --action settings.set
cargo run -p sujinn-cli -- secrets DEEPSEEK_API_KEY
# 在服务端机器上保存密钥（从 stdin 读，不经过会话）
echo -n 'sk-...' | sujinnd secret set DEEPSEEK_API_KEY

# 远程设备：先在服务端生成配对链接，再在客户端换票
cargo run -p sujinn-server -- pair
cargo run -p sujinn-cli -- pair 'sujinn://pair?endpoint=ws://host:8787/rpc&ticket=...'

# 浏览器聊天页（先构建；服务端默认从 ./web/dist 提供服务）
cd web && pnpm install && pnpm build
# 在服务端生成配对链接，用浏览器打开其中的 http://.../#pair=... 链接
```

默认只监听 loopback。远程访问要加 `--bind <内网或 Tailscale 地址> --allow-insecure`；公网源地址还要加 `--allow-public`。

主 Bot 默认用 `dsh` 后端（需要本机有 `dsh` 并在它的 Models 页或环境变量里配好模型密钥）；没有 `dsh` 时自动退回 `stub`（原样回显）。可用 `--lead stub|dsh` 指定。DSH 每轮执行都写一份私有 Cordis patch，不改用户的 DSH profile。

主 Bot 的编排工具来自同目录的 `sujinn-mcp`（`cargo build` 会一起构建）；找不到时会警告，主 Bot 只能聊天。可以用 `SUJINN_MCP_BIN` 指定路径。这个 MCP 进程拿的是受限令牌（只能调项目、Bot、任务、子任务和记忆方法），不是本机全权令牌。

任务工作区：cwd 在 git 仓库里的任务会自动登记项目并创建 worktree（`$SUJINN_HOME/worktrees/<project>/<task-slug>`，分支 `<workspace.branch_prefix><task-slug>`，默认 `sujinn/`）；普通文件夹任务原地执行。worker 不提交，服务端在任务验收后把 worktree 的改动提交到任务分支；全部子任务通过后任务进入 `awaiting_merge`，由用户选择合并、保留分支或丢弃。`workspace.worktree_root`、`workspace.branch_prefix`、`workspace.cleanup_days`（默认 7 天）可配置；合并后的分支到期后自动清理。共享 `shared_dirs` 用软链、`copy_files` 用复制，都要求在 `projects.configure` 时确认是 gitignore 路径。

## MCP 工具

| 工具 | 作用 |
|---|---|
| `bot_list` `bot_create` `bot_update` `bot_archive` | 管理长期存在的 Bot（角色、提示词、权限、后端） |
| `project_list` `project_add` `project_configure` | 登记项目，设置 worktree 起点 base_ref、共享软链目录和复制文件 |
| `task_create` `task_get` `task_list` | 创建任务（spec 加子任务 DAG）和查看状态 |
| `task_update_plan` `task_pause` `task_resume` `task_cancel` | 重规划、暂停、恢复、取消任务 |
| `task_diff` `task_merge` | 查看隔离分支的改动；合并、保留分支或丢弃（merge / keep / discard） |
| `subtask_get` `subtask_accept` `subtask_retry` `subtask_send` | 查看、验收通过、退回重做、补充要求 |
| `memory_recall` `memory_write` `memory_lessons_add` `memory_list` `memory_forget` | 检索、写入语义事实、添加教训、查看或遗忘长期记忆 |
| `settings_get` `settings_set` `secrets_status` `backends_status` `audit_list` | 查看/修改设置、检查密钥和后端、查审计 |
| `approval_list` `approval_resolve` | 查看审批；用户明确同意或拒绝后记录决定 |

说明：M3 的任务创建后立即派发（审批闸门在 M6）；子任务在任务的 `cwd` 里直接执行（worktree 隔离在 M4）；主 Bot 和 worker 的 DSH 权限请求默认拒绝，等 M6 接入策略引擎。主 Bot 调 `task_create` 时 `complexity` 必填，系统按复杂度表校验（协议字段对旧客户端保持可选）；失败的子任务会自动重试，次数用 `limits.max_attempts` 配置（默认 2，含第一次）。

## 记忆

记忆文件在 `$SUJINN_HOME/memory/`：`preferences.md`、`projects.md`、`history/YYYY-MM-DD.md`。语义事实（`pref.*`、`project.*`、`user.*`）、情景和教训（`lesson.*`）在 SQLite 的 `memory_*` 表里。用户明示写入固定置信度 1.0；LLM 整合写入需要置信度 ≥ 0.8。检索默认用 jieba 预分词的 FTS5 关键词；配置了嵌入提供者后，语义用 `0.6·向量 + 0.4·关键词`，情景按 `cosine × (0.7 + 0.3·importance) × exp(−0.03·days)` 排序后做 MMR，低于原始 cosine 门槛的会被过滤。

嵌入提供者用设置项切换：

```bash
# 默认 local 需要 embed-local 特性（本构建没有，自动退回关键词）
# 可选 api / ollama / none
sqlite3 "$SUJINN_HOME/sujinn.db" "INSERT OR REPLACE INTO settings (key,value,updated_at,updated_by) VALUES ('memory.embedding_provider','ollama',$(date +%s%3N),'user');"
```

设置也可以直接写 `settings` 表（要有 `sqlite3` 命令；服务端还没有 `settings.set` 的 RPC，M6 会提供带审计的设置接口）。`api` 提供者读 `SUJINN_MEMORY_EMBEDDING_API_KEY`（或启动 sujinnd 时注入环境变量），`memory.embedding_api_url`、`memory.embedding_api_model` 指定地址和模型；`ollama` 用 `memory.ollama_url`、`memory.ollama_model`（默认 `http://127.0.0.1:11434`、`qwen3-embedding:0.6b`）。嵌入失败会自动降级为关键词检索，不会阻塞对话。

整合的后台检查每 60 秒跑一次：待整合用户消息达到 `memory.consolidate_every_messages`（默认 30）时整合偏好、项目、语义；空闲达到 `memory.idle_consolidate_secs`（默认 3 小时）时整合历史、情景和隐含教训。整合使用 `dsh --profile headless --permission-mode read-only --approval-policy never`；没有 DSH 或没有模型密钥时只记录错误、游标不前进。`SUJINN_DSH_BIN` 可指定 dsh 路径；`sujinn memory consolidate` 可手动触发。

## 设置、审批与安全

- 默认 `approval.policy=plan`：`tasks.create` 返回的状态是 `draft`，同时返回一个 `task_plan` 审批；批准确认后任务才 `active`。`step` 策略下每个子任务第一次派发前有 `subtask_step` 审批；`auto` 不拦计划。`approval.auto_accept=true` 时 worker 正常结束会自动验收。
- 危险动作默认要审批：`approval.dangerous_actions` 默认只含 `merge`，所以 `tasks.merge` 先返回待处理的 `merge` 审批（`merged=false`），批准后才真正合并；`tasks.merge` 的 `discard` 在列表里写了 `delete` 时也要审批。
- 权限请求走策略引擎：读类工具和 `WebFetch`/`WebSearch` 放行；`write/edit/delete/move` 必须在工作区内；Bash 命中拒绝列表直接拒绝，命中允许列表放行，其他按 `approval.policy` 决定（`auto` 放行，`plan`/`step` 发审批并等 `approval.permission_timeout_secs`，默认 600 秒后拒绝）。允许/拒绝列表用 `worker.allowed_commands` / `worker.denied_commands` 追加。
- 审批和设置修改写审计；审批状态保留在 `approvals` 表，服务启动时把上次遗留的 `permission` 审批标成过期。Web 聊天/任务页顶部会列出待审批项。
- `budget.task_tokens` 用完会暂停任务；`budget.daily_tokens` 用完会停止派发新子任务并周期性提醒。`limits.stall_warn_secs`（默认 1200）发 `stall.warning`，`limits.stall_kill_secs`（默认 3600）取消 worker 并走失败重试。
- 密钥：`sujinnd secret set NAME` 把值写到 `$SUJINN_HOME/secrets/NAME`（目录 700、文件 600）；也可以在启动 sujinnd 时用 `SUJINN_<NAME>`（内置回退只认 `DEEPSEEK_API_KEY`、`OPENAI_API_KEY`、`ANTHROPIC_API_KEY`、`GEMINI_API_KEY`、`MEMORY_EMBEDDING_API_KEY`）。密钥只注入 Lead/worker/记忆整合子进程，不进入 sujinnd 自己的环境；`secrets.status` 只返回是否设置和来源。
- 部署见 [deploy/README.md](deploy/README.md)：systemd 单元在 `deploy/sujinnd.service`，Docker 构建在 `Dockerfile`。Docker 镜像不含 DSH，需要时自行安装；当前版本没有检测沙箱后端，`worker.permission_fallback` 和 `notify.webhook` 还没实现。

## 许可证

本项目以 **GNU Affero General Public License v3.0**（SPDX：`AGPL-3.0-only`）授权，
全文见 [LICENSE](LICENSE)。Copyright (C) 2026 embalmer-Y。

第三方组件、参考资料和外部 CLI 服务保留各自许可证；仓库内 `licenses/` 下的
文件以及各依赖的许可声明不因本项目许可证而改变。tawcroot 源码是 MIT（完整
TAWC APK 因打包 `termux-extrakeys` 而为 GPL-3.0，本仓库只编译 tawcroot）；
随 APK 分发时需保留其 MIT 文本（已放在 `licenses/tawc-MIT.txt`）。rootfs 还包含
Node 24.22.3 和 DSH 0.3.0-rc.2（MIT），许可证文本在
`licenses/node-LICENSE.txt` 和 `licenses/dsh-MIT.txt`。PRoot 等其他组件的许可证
仍需逐个核对。云端控制面按闭源规划，不包含本仓库的 AGPL 代码。
