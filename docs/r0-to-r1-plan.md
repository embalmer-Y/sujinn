# R0 → R1 下一步执行计划

> 日期：2026-12-28（Asia/Shanghai）。状态：**执行中**（先做不阻塞决策的 P0/引擎级部分）。
> R0 正式评测报告：`eval/reports/r0-2026-12-28-deepseek-v4.1-flash-1214/README.md`。

**实施记录（2026-12-28，用户已说“开始”，先做不阻塞决策的 P0/引擎级部分）**：
已实现逐网关调用按时间计费的 `cost_micros`、固定基础价 `base_cost_*` 和嵌套
`base_pricing` 报告、`retry_run_rate`、可选表列归一化，并完成
`eval/task-audit-2026-12-28.md`。R1 预检：本机缺 JDK/Gradle/ADB/Android
SDK/NDK/tawcroot；DSH 原生工具裁剪单测在全 workspace 测试中通过，逐调用
usage 已落到网关/eval，但尚未抽成独立 R1 engine 组件。

**实施记录（2026-12-29）**：用户要求“继续按照计划推进”。已完成 R0.1
base/actual 独立预算：suite/run 增加 `base_budget_micros`，基础价嵌套报告按
自己的预算重算成功与预算曲线，meta 记录两套价格场景和预算，校准脚本分别按
P90×1.5 计算 actual/base B。生成候选任务集
`eval/suites/r0.1-candidate.json`（rs02 语义验收、receipt file/amount 归一化、
bd04 边界提示），新增 `test_r01_fixes.py` 与预注册协议
`docs/r0.1-protocol.md`。当前校准复用谷时旧 dev 运行
（`off_peak_only_legacy`），两套 B 暂定 9200，**actual 预算仍需覆盖峰谷的
dev-20 A 重校准**；独立 holdout、Android 工具链/许可证决定、R1 手机 App 代码
仍未完成。以上是价格双预算实现的历史记录；**随后已由 2026-12-29 的 token
主预算决定取代，不再需要峰谷货币校准**。以下计划仍是待办主线。

**实施记录（2026-12-29，R1 引擎级）**：开发网关新增本地任务令牌管理接口
（`POST /v1/task-tokens`、`GET /v1/task-tokens/current`、
`DELETE /v1/task-tokens/{token_id}`），按 token 的模型 allowlist、TTL 和
累计总 token 检查预算，超出返回 402；可用 `--require-task-tokens` 拒绝旧
无预算 token。引擎新增 `TaskBudget` / `AttemptLease`：每次尝试只拿剩余预算，
token 或尝试上限到达后拒绝新尝试，为 C 臂 token 轮换提供契约。测试覆盖签发/
预算耗尽/撤销/过期/模型不允许/管理接口隔离。详见
`docs/task-token-contract.md`。尚未完成：并发预留、App token proxy/Keystore/
账号鉴权、正式云控制面与 DSH 编排接线。真实 DSH 负向集成测试已手动运行
（`cargo test -p sujinn-adapters --test dsh_gateway -- --ignored`）：本地 mock
让模型返回 `bash` 调用，DSH 记录 failed 工具结果、标记文件未生成、最终文本
来自 mock；`tool-web`/`web-fetch-http` 仍由 patch 单元测试断言禁用。该测试
证明固定工具面阻断原生 shell，**不证明外网访问阻断，也不证明固定工具审批
边界**；MCP/固定工具的审批和真机隔离仍需后续验证。

**实施记录（2026-12-29，token 主预算）**：用户明确价格预算不需要精确到
货币，“只需要确定 token 和缓存命中率”。据此撤掉峰谷价格预算校准要求：
新增 `budget_tokens`（`tokens.total`，含缓存读/推理）为主预算，
`eval/calibrate_token_budget.py` 用 dev-20 A 臂 P90×1.5 得到
**B_tokens=40305**（dev A 缓存命中率 0.9434）；报告新增 token 成功/CI、
tokens/success、token 预算曲线、token 比较、总 token/分位/五桶和
缓存命中率；C 臂按累计总 token 停止重试；`meta.json` 记录 token 为主预算。
生成 `eval/suites/r0.1-token-candidate.json`（不是独立 holdout），价格/成本
字段降级为诊断。另同步把 R1 网关任务令牌预算、引擎 `TaskBudget` 和 5 个
模板预算统一为 token（网关按累计 token 拒绝，模板暂用 40305）；R0 后验
token 诊断：A/B/C/D 为
89.3%/91.9%/88.8%/90.9%，A−B 仍不显著（约 −2.6pp，p≈0.32），缓存命中率
95.3–95.9%；这只是诊断，不替代预注册结果。独立 holdout、正式 token 预算
重跑仍未完成；Android 工具链随后完成（见下）。

**实施记录（2026-12-29，Android 工具链）**：在用户确认空间和许可证后，本机
安装 OpenJDK 17、Gradle 9.9.4、Android SDK：cmdline-tools 24.0、
platform-tools 37.0.3、platforms android-36 与 android-37.2、build-tools
36.0.0 与 37.0.0；全部 Android SDK 许可证已接受（`/opt/android-sdk/licenses`）。
新增 `apps/android` 最小 Kotlin + Compose App（`compileSdk 37.2`、
`targetSdk 36`、`minSdk 29`、AGP 9.5.3、Compose BOM 2026.12.00），用 AGP 的
`linux_arm64` aapt2 成功生成 `app-debug.apk`（约 32MB，包名
`com.sujinn.app`，v2 debug 签名已用 `apksigner` 验证）。本机官方 SDK 的
`adb`/build-tools `aapt2`/新的 `android` CLI 是 x86_64，不能直接执行；
`sdkmanager` 通过 Java `SdkManagerCli` 包装可用。APK 已由用户在真机手动安装并
启动成功；自动化安装/调试仍需 ARM64 `adb`。App 目前只是工具链烟测，尚无 tawcroot、ACP/IPC、
SAF/FGS、Keystore 或业务界面。

**实施记录（2026-12-30，手机内开发 dogfooding）**：安装 Ubuntu ARM64 `adb`
34.0.4（server 启动成功，无线调试尚未由用户开启/配对）；安装官方 NDK
`31.0.16996043`（r31-beta1，唯一提供 Linux ARM64 主机工具链的官方版本；
NDK 28.2 稳定版只有 x86_64 Linux），并从 tawc 固定提交
`a49a4075228f4801dadc1eee584aed33fe8ea4ce` 的 tawcroot 源码编译出
`libtawcroot.so`（118,416 字节，aarch64 静态 ET_EXEC，无 PT_INTERP）。新增
`runtime/tawcroot/build.sh`、`runtime/guest-hello/` 和 App smoke：
`apps/android` 可运行 guest `/bin/hello`、启动常驻 `/bin/hold` 并停止，
APK 已构建成功（约 32MB），**用户已安装并报告 App 正常工作（2026-12-30）**；
首次无线 adb 配对因配对端口已关闭而失败，待新的配对会话。许可证事实更正：tawc 源码
MIT，完整 TAWC APK 因 `termux-extrakeys` 为 GPL-3.0；本仓库只编译 tawcroot，
已加入 MIT 通知（`licenses/tawc-MIT.txt`）。经验与未来“用户手机内编译调试
App”的能力映射见 `docs/mobile-android-dev.md`。

**实施记录（2026-12-31，无线 adb 与 smoke 验证）**：用户先发“开始”并保持
配对窗口打开；助手通过 DSH 手机操控读屏取得当次配对码/端口，执行
`adb pair` 成功，随后读取无线调试主页的连接端口并 `adb connect`；设备为
Xiaomi 15（Android 17）。无线 `adb install -r` 成功安装 App 0.2.3
（versionCode 5）；`adb logcat`、`adb shell am start`、`uiautomator dump`
可用。该机 `adb shell input tap` 被 `INJECT_EVENTS` 拦截，因此新增仅供
调试的 `autorun_hello`/`autorun_hold` intent extra 做自动验证：hello 输出
`guest boot ok: tawcroot works`、`exit=0`；hold 启动后停止，退出码 143，
无崩溃。修复了停止时 `InterruptedIOException` 被误报为“启动失败”的问题。
配对码/端口为当次动态信息，未写入仓库。

**实施记录（2026-12-31，R1-A engine boot）**：构建 release `sujinnd`（24.6MB）、
`sujinn-mcp`（10.1MB）和 Ubuntu 24.04.5 arm64 rootfs（约 43MB tar，App 内解包约 142MB），App 0.3.0 增加
`rootfs-ubuntu` 启动入口（`--lead stub`，127.0.0.1:8787）。App 通过
tawcroot 启动 `sujinnd` 并输出 `sujinnd_ready`；经 `adb forward` 验证
`/api/health` 返回 200、`/api/ready` 返回 ready；界面显示 `engine 就绪`，
真机进程列表可见 `sujinnd`，无崩溃。过程中修复两个环境问题：Ubuntu base
缺 CA 证书导致 reqwest panic，以及 App 数据目录不能创建硬链接（tar 改用
`--hard-dereference`）。rootfs 通过 adb + `run-as` 推入，尚未做成 APK
资产/签名包；DSH ACP、固定工具和 token proxy 属于下一阶段。验收标准与证据
见 `docs/r1-engine-boot-gate.md`。

**实施记录（2026-12-31，R1-B1 DSH ACP + mock 网关）**：rootfs 增加 Node
24.22.3、DSH 0.3.0-rc.2、DSH `acp` profile、`sujinn-gateway` 和开发期启动
wrapper；App 0.4.0 以 `--lead dsh` 启动 engine。真机日志确认
`configured a DSH provider from environment` 和
`lead backend: dsh version=Some("0.3.0-rc.2")`；通过 `adb forward` + `sujinn`
CLI 发送聊天，DSH ACP 经本地 mock 网关返回 `sujinn dev gateway mock reply`，
`sujinn-mcp` 被启动，无真实付费模型调用。当前 rootfs 约 261MB tar、App 内解包
约 859MB。wrapper 和 dummy gateway key 仅开发期使用；固定工具/MCP 任务闭环、
任务令牌预算、FGS/SAF 与 rootfs 打包仍待办。门禁见
`docs/r1-dsh-acp-gate.md`。

**实施记录（2026-12-31，R1-B2 固定工具 + 任务令牌 + App 面板）**：engine
默认对 DSH 启用固定工具，Worker 自动挂载 `sujinn-tools-mcp`（root=任务工作区）。
新增本地 `TokenBroker`：gateway 以 `--require-task-tokens` 运行，Lead 启动时
签发一个令牌，Worker 每次尝试按剩余预算签发短期令牌并结算/撤销；任务预算耗尽
会暂停任务，修复了暂停时子任务卡在 running 的问题。宿主验证 Worker 通过固定
工具写出 `done.txt`（任务 done，attempt tokens=5689）；预算=1 时 paused/
interrupted。App 从 0.5.0 起新增任务面板（OkHttp WebSocket/JSON-RPC），
0.5.4 加入任务计划审批（默认 `approval.policy=plan`，App 调用
`approvals.resolve`）。
真机阶段补齐了 rootfs 的 git、App 的 `INTERNET` 权限（Android 17 下缺权限会
以 `socket failed: EPERM` 拒绝 loopback），并修复暂停时子任务卡在 running。
App 0.5.4 在真机自动完成创建→计划审批→执行→验收并显示交付物（token 结算 5706）；
`verify-engine.sh` 与 `verify-worker-task.sh` 均 PASS。门禁见
`docs/r1-worker-task-gate.md`。

## 0. 当前判断

R0 的 40+8 任务、四臂、K=8 真实模型运行已经完成（1536 次，报告与原始
证据已入库）。结果：A/B/C/D 的 success@B 为 65.9%/60.9%/66.4%/63.3%；
B/D 的原始验收率高于 A，但成本更高，在本轮预算下没有可证明的记忆收益；
`rs02-compare-runtime`、`bd04-far-image-ocr` 原始验收为 0/32；B=9200 的
统一预算由谷时开发 A 臂校准，而正式运行跨越峰时，430 个验收通过的 run
超预算，这是最大的评测口径问题。2026-12-29 用户决定 R0.1 主预算改为总
token（当前 dev 校准 `B_tokens=40305`），缓存命中率单列；货币/价格预算
降级为成本诊断，不再做峰谷价校准。

因此建议按 v2 设计的“继续/调整”分支处理：

- **R0 产物达标，但记忆假设未通过**；不要把当前经验库作为产品默认。
- **R1 手机运行时 spike 可启动**，因为 DSH/engine/固定工具/令牌代理与
  是否使用记忆互不依赖；R1 默认走 A/C 行为。
- **R0.1 口径修复与任务复核并行做**，任何新的记忆结论必须来自修正后的
  协议和新的验证集；不要继续用旧测试集调经验库。
- 大规模 UI、云账号/计费、公开服务线仍等 R1 gate，不在本轮投入。

## 1. P0：R0.1 评测口径与任务质量修复

预估：1–2 个工程日；不消耗新的正式测试预算（如需要重跑，先冻结新协议）。

### 1.1 token 主预算口径（2026-12-29 用户决定）

用户明确不需要精确到货币价格、只需要 token 和缓存命中率。当前口径：

1. 主预算是每任务 `budget_tokens`，指标为 `tokens.total`（五桶合计，含
   缓存读和推理 token）；从 dev-20 A 臂 all-task 最近秩 P90×1.5 校准，
   当前 `B_tokens=40305`。
2. 缓存命中率按臂累计报告：
   `cache_read / (input_uncached + cache_read + cache_write)`；它是诊断，
   不是预算上限。
3. 报告给 `success_at_token_budget`（含任务级 CI）、
   `tokens_per_success_at_token_budget`、`token_budget_curve`、
   `token_budget_exhausted_rate`、token 分位/五桶、token 配对比较；C 臂
   按累计总 token 决定是否重试。`meta.json.budgets.primary=tokens`。
4. 价格/成本字段、逐调用峰谷价、`base_pricing` 双价格能力只保留作历史兼容
   和成本诊断，不再作为 R0.1 主结论，也不再要求峰谷覆盖的货币校准。
5. retry 指标保留 `retry_run_rate`（per-run）和 `retry_rate`
   （额外 worker 会话/任务）。

验收：token 预算校准/测试、C 臂 token 门控单测、token/缓存报告通过；已用
R0 运行做只读后验诊断，但不把后验诊断当作新的预注册结论。另见
`docs/r0.1-protocol.md`。

### 1.2 任务集 QA 和新版本

1. 对零原始验收任务做可解性审计：`rs02-compare-runtime`、`bd04-far-image-ocr`
   必须先有参考解或明确判定为无效任务；`bd04` 的 300 秒超时和单次高成本要
   单独评估。对 `receipt_archive` 整体和 r04/r08 的低通过率做任务/验收差异分析。
2. 每个任务需要“参考解 + 独立验收”的交叉检查；验收只检查交付规格，不能依赖
   未声明的模型内部状态。对边界任务，原始验收 0 的任务不能默默计入主集；
   应在报告里单独说明。
3. 任何任务/验收改动都写新 suite 版本：当前 40+8 标记为 **R0 pilot**；
   新版本只有在复核通过后冻结。修改后的任务不能用旧结果作同一基线比较。
4. 记忆库相关实验只在 `dev-20` 上迭代；要声称记忆改善，需要一个**新的**、
   未在调参中使用的 holdout（优先真实脱敏任务，不是旧测试集）。

验收：零验收/不可解任务清单及处置决定；新 suite 版本的验收自检；
`dev-20` 与新 holdout 的实例隔离；不把新结果混入旧 R0 报告。

### 1.3 经验库（研究轨，不阻塞 R1）

当前 5 张卡是手工 Task Playbook，开发集验证通过但在 R0 分任务族上有明显
退化。下一步只做小步、以 dev 为准的迭代：

1. 从 dev 成功轨迹或失败复盘里抽取/修改候选卡，记录来源和验证证据；不要用
   旧测试集逐族结果反向写卡。
2. 试验按任务族/触发条件选择是否注入，并保留 A（无记忆）和 C（等预算重试）
   作为必需基线；卡片要控制长度，额外输入 token 计入模板。
3. 继续使用严格验证：每卡至少 2 次独立 verified success、来源任务、最近
   验证时间、`harm_rate<0.05`；另加独立 harm 检查，不把“工具面受限”当作
   harm 审计。
4. 只有通过设计中的 B/C 决策规则才考虑进入 R2；否则 R1 默认不带记忆。

验收：dev-only 候选库与验证报告；是否继续投资的明确 go/no-go。

## 2. P1：R1 手机运行时 spike

R1 目标不是做完整产品，而是证明手机上的最小闭环可运行、可受限、可计费：
tawcroot + Rust engine + DSH ACP + 固定工具 + 本机 token proxy + SAF/FGS +
最小服务槽。

### 2.1 工具链 preflight（2026-12-30 更新）

已完成：

- OpenJDK 17、Gradle 9.9.4、Android SDK cmdline-tools 24.0 /
  platform-tools 37.0.3 / platforms android-36 与 android-37.2 /
  build-tools 36.0.0 与 37.0.0；全部 SDK 许可证已接受。
- 最小 Kotlin + Compose App 已建在 `apps/android`，AGP 9.5.3 使用
  `linux_arm64` aapt2 成功编出 debug APK；`targetSdk=36`，`minSdk=29`。
- Ubuntu ARM64 `adb` 34.0.4 已安装；NDK 31.0.16996043（r31-beta1，Linux
  ARM64 主机）已安装；tawcroot 已从固定提交编译，App smoke 已包含 tawcroot
  与 guest `/bin/hello`、`/bin/hold`，APK 已生成。
- 无线调试配对/连接成功（2026-12-31，Xiaomi 15 / Android 17）；
  `adb install -r`、`adb logcat`、`am start`、`uiautomator dump` 可用；
  guest hello/hold 已通过 adb 自动验证。
- R1-A engine boot 通过（2026-12-31）：Ubuntu 24.04.5 rootfs + release
  `sujinnd` 在 guest 内启动，`sujinnd_ready`、`/api/health`、`/api/ready`
  和进程存活全部验证。
- R1-B1 DSH ACP 通过（2026-12-31）：engine 选择 DSH 0.3.0-rc.2；本地 mock
  网关下完成 `chat.send` → DSH ACP → 回复，`sujinn-mcp` 已启动；无真实模型费用。
- R1-B2 通过（2026-12-31）：Worker 固定工具任务闭环、任务令牌签发/结算/
  撤销、预算耗尽暂停；App 0.5.4 任务面板在真机创建、审批计划、验收并显示交付物；
  engine 与 worker 门禁回归通过。

仍缺：

- 无线调试需保持开启；连接端口变化后需用户提供当前端口（配对只需首次）。
  该机 `adb shell input tap` 被 `INJECT_EVENTS` 拦截，UI 自动化需要 App
  测试入口、instrumentation 或手机操控。MIUI 对 `adb install` 需要手机确认，
  App 可能需手动安装。
- 剩余产品化项：App 原生 token proxy/Keystore、云端模型网关、FGS、SAF 等；
  rootfs 还需要打包/签名/更新流程，不能只依赖 adb 注入。
- 产品化决定：客户端/引擎已采用 AGPL-3.0-only（2026-12-30，仓库根 `LICENSE`
  已切换），云端控制面按闭源规划；tawcroot 源码 MIT（完整 TAWC APK 的 GPL
  来自 `termux-extrakeys`），云账号/模型网关控制面仍需确认。这些阻塞
  产品化，不阻塞引擎级验证。

### 2.2 引擎级验证（不依赖 Android SDK，可先做）

1. **DSH 工具面裁剪**：验证 profile/patch 能移除 Bash/Terminal/WebFetch/
   用户技能，只留 sujinn 固定工具；做一项“恶意任务尝试调 shell/外网”的
   负向测试，并记录审批边界。
2. **ACP + token proxy 契约**：本地网关按任务发短期 token；每次模型调用
   写 usage；engine 读取任务用量并在预算到达时拒绝新调用；API Key 不进入
   guest/app。为多尝试（C）设计 token 轮换。
3. **固定工具/验收/工作区**：在隔离工作区完成 convert/表格/票据/调研/
   定时五类最小路径，禁止原生工具泄漏。
4. **服务线最小契约**：`sujinn-services` 已实现的签名目录、下载校验、
   安全解包、独立服务槽、许可证接受、卸载，补一个可运行的本地 directory
   与 Service Manager 端到端测试；真实生产 key 和商店政策留在 R3。

验收：负向工具裁剪测试、token 预算拒绝测试、usage/token 账本一致性测试、
服务槽端到端测试。全部不依赖真实厂商 key 也能跑（本地网关/mock 上游）。

### 2.3 Android 最小闭包（tawcroot + engine boot + DSH/固定工具任务已通过；产品化未完）

1. Kotlin/Compose 最小 App：启动/停止 tawcroot guest，用 ACP/IPC 调 engine，
   SAF 导入/导出，Keystore，FGS 通知，任务卡/审批，设备电量/热探针。
2. DSH/固定工具/MCP 在本机跑通一个文件任务；没有任意 shell。
3. 用本地网关跑通“用户提交 → token 发放 → 模型调用 → 用量/成本 →
   独立验收 → 交付物”的完整链路；模型 key 不出现在 APK/guest。
4. 按设计 v2 的 R1 通过条件验收：真机冷启动、文件任务、FGS、密钥、
   安全验证通过；工具面可精确裁剪并审批；后端抽象可接第二后端；
   仓库/包内无第三方 CLI；服务槽/下载校验链路可行。
5. 设备 guardrail 参考评测标准：30 分钟熄屏文件任务净电量 ≤5%、热状态
   ≤3、电池温度 ≤42℃、峰值 PSS ≤1.5GB（若当前设备达不到，记录并降级）。

### 2.3.1 阶段门禁：R1-A Engine boot

通过标准与实测证据见 [R1-A Engine boot 门禁](r1-engine-boot-gate.md)，本阶段
要求真机内 Ubuntu 24.04 rootfs + `sujinnd` 启动成功、`sujinnd_ready` 输出、
`/api/health` 与 `/api/ready` 通过、`sujinnd` 进程存活。**2026-12-31 已通过**
（`--lead stub`；DSH ACP/工具闭环是下一阶段）。之后每次环境/启动相关改动都要
回跑 `runtime/rootfs/verify-engine.sh`，除非明确记录例外。

### 2.3.2 阶段门禁：R1-B1 DSH ACP + 本地 mock 网关

通过标准与证据见 [R1-B1 DSH ACP 门禁](r1-dsh-acp-gate.md)。本阶段要求：
engine 选择 DSH lead、配置本地 mock provider、通过 `chat.send` 完成 DSH ACP
一轮回复、启动 `sujinn-mcp`，且不调用真实付费模型。**2026-12-31 已通过**。
后续每次 DSH/provider/rootfs 相关改动都要回跑 engine 门禁和本页的聊天门禁。

### 2.3.3 阶段门禁：R1-B2 固定工具任务 + 任务令牌预算 + App 任务面板

通过标准与证据见 [R1-B2 门禁](r1-worker-task-gate.md)。**2026-12-31 已通过**：
Worker 只能用固定 MCP 工具完成 `done.txt` 文件任务，网关强制任务令牌并按
token 预算拒绝，engine 结算/撤销任务令牌；App 0.5.4 任务面板在真机完成创建、
计划审批、执行、验收并显示交付物；`verify-engine.sh` 与
`verify-worker-task.sh` 回归通过。
之后每次 Worker/预算/任务 UI 相关改动都要回跑本门禁。

### 2.4 第二后端/服务线 spike（工具链和后端抽象就绪后）

Qwen Code 作为第二后端 ACP 适配器，开发者临时下载，不进入仓库/APK/基础
rootfs；只把适配器和契约测试放进仓库。服务槽先作为内部/开发者功能，
不开放公开服务线；公开仍需要强隔离、许可/ToS 和商店政策评审。

## 3. R1 之后的入口（R2，先不做）

- 原生 App 完整对话/任务卡/审批/交付，云账号/订阅/模型网关，内部 beta；
- 可选 CLI 服务 alpha；
- 真实用户任务集、记忆产品或明确砍掉；商店/法务预审。

只有 R1 通过且 R0.1 有明确记忆结论后，才进入 R2 的大规模 UI/云投入。

## 4. 建议顺序

1. **第一批（现在）**：R0.1 token 预算/任务 QA 的代码与文档；R1 引擎级工具裁剪、
   token proxy 契约；Android SDK 工具链已验证（tawc/云许可证仍待确认）。
2. **第二批**：在 `apps/android` 最小 App 上接 tawcroot + DSH ACP；
   同时跑 dev-only 记忆候选实验。
3. **第三批**：最小服务槽/Qwen Code 适配器 spike；R1 gate 评审。
4. **R2 决策**：通过后做 App 与云控制面；否则继续修 R1。

## 5. 需要用户确认的事项

1. **Android 构建环境（2026-12-31 更新）**：JDK/Gradle/SDK/NDK 已装并验证
   最小 APK；ARM64 adb、无线调试、tawcroot 和 guest smoke 已通过；后续仍需
   用户保持无线调试开启（每次端口变化可能需重连）。若无线链路不可用，回退
   手动安装 APK 与 App 内日志导出。
2. **运行时许可证（2026-12-30 已定客户端/引擎 AGPL-3.0-only）**：仓库根
   `LICENSE` 已切换；tawcroot 源码 MIT（完整 TAWC APK 的 GPL 来自
   `termux-extrakeys`，只编译 tawcroot），PRoot 等其他组件的许可证仍需
   逐个核对；云端控制面按闭源规划。
3. **R0.1 主口径（2026-12-29 已决定）**：使用总 token 预算
   （`B_tokens=40305`），缓存命中率单列；不再按峰谷货币价校准。
4. **测试集政策**：是否同意把本轮 40+8 视为 R0 pilot，新增独立 holdout
   后再对记忆做最终确认？
5. **记忆默认**：R1 默认 A/C（无记忆）；当前经验库只作研究资产，是否同意？
6. **云控制面/工具边界**：v2 §12 的云账号/网关、默认固定工具无 shell、
   可选 CLI 单独授权这三项是否按现提案执行？这影响 R1 的 token proxy 和
   权限模型。

## 6. 不做什么

- 不在旧 R0 测试集上继续调经验库或反复跑正式矩阵。
- 不在 R1 gate 前投入大规模 Compose UI、云订阅/支付、商店材料。
- 不把当前 5 张手工经验卡当作已证明的产品能力。
- 不把服务槽/路径隔离说成沙箱；可选 CLI 公开仍等强隔离/许可/ToS/商店门禁。
