# 手机本地运行时与安全（deep-07）

> 调研日期：2026-12-27（Asia/Shanghai）。只读调研，未改 sujinn 代码，未提交 git。
> 问题：sujinn 手机 App 应采用什么本地运行时？Android 的后台、存储、商店与安全边界实际允许什么？本地小模型是否值得替代云 API？
> 方法：阅读 `/opt/dsh-go`、`/opt/dsh`、`/opt/dsh-app` 与本机 DSH Go 诊断；检索/抓取 Android 官方文档、AOSP、开源项目源码与 issue、厂商审核规则；所有关键判断标注证据强度与来源。

## 0. 结论速览（编号 + 证据强度）

证据强度：**A**＝官方文档/AOSP/项目源码或本机诊断可直接核对；**B**＝项目 README、issue、单一第三方或官方二手说明；**C**＝推断或尚未验证。

1. **【A】技术可行，但“本地”应指本地执行，不应默认本地推理。** DSH Go 2.3.3 已在 Android 17 手机上跑起 Ubuntu 24.04 + Node 24 + DSH，使用 `tawcroot` 启动，引擎冷启动 3.0–4.2 秒；但模型调用仍走云端。
2. **【A】2026 年的现实路线是 `tawcroot` 优先、PRoot 兜底、AVF 作为可选高级模式。** DSH Go 当前运行态已不用 PRoot；PRoot 在 Android 17 上出现过 `execveat` 未翻译导致全线失败；AVF 独立内核隔离更强，但第三方通常要 ADB/系统授权，不能作为默认安装路径。
3. **【A】Android 上没有“任务级沙箱”。** PRoot/tawcroot 都只是同 UID 的路径/系统调用改写，不是安全边界；guest 内所有命令共享整个 App 的权限。DSH 在无 bubblewrap/Landlock 时会对 `read-only`/`workspace-write` 报 `SANDBOX_UNAVAILABLE`，绝不自动降级。
4. **【A】后台保活是最大的可靠性问题。** 前台服务有类型限制；Android 15 的 `dataSync` 为 24 小时累计 6 小时；Android 16 对 FGS 期间启动的后台作业有配额；Android 12+ 的 phantom process 默认系统级阈值是 32，且会杀背景 App 的 CPU 超限子进程。**不能承诺 24/7 常驻、精确准点或“关掉 App 也跑完”。**
5. **【A/B】`/sdcard` 不是工作区。** 共享存储是 FUSE，不能建硬链接/符号链接，通常 noexec；`MANAGE_EXTERNAL_STORAGE` 是特殊权限且有商店审核限制。默认应“导入到 App 私有工作区、完成后导出”，而不是把 `/sdcard` 直接 bind 成工作区。
6. **【B】本地小模型只能做辅助，不应做主 Agent。** 高端机上 1.5B–4B 约 10–40 tok/s，但长上下文首 token 可达 20 秒以上，持续生成 5 分钟即明显降频；3B 级模型在 8GB 机上勉强可用。DeepSeek 云端 2026-12 的价格下，大多数任务用云模型更便宜、更可靠。可把本地模型用于离线兜底、意图分类、ASR/脱敏、摘要。
7. **【B】商店分发决定架构。** targetSdk 28 的“侧载路线”已无法满足 Play 2026-08-31 后的 API 36 要求，也不适合中国主流商店；targetSdk 36 + tawcroot 有技术依据（TAWC 计划 target 36），但需要 16KB 对齐、FGS 类型、AIGC/APP 备案等一套材料。**首次安装需按约 1GB 运行时空间设计，更新不能依赖运行时下载可执行代码。**
8. **【A/B】sujinn 现状有两个必须先解决的阻断点。** 现有 DSH 适配器只生成 `read-only`/`workspace-write`，手机没有沙箱后端，命令会被拒；现有密钥通过环境变量注入 DSH 子进程，同一 App UID 的 guest 可读 `/proc/<pid>/environ`。手机版需“移动权限档 + 原生密钥/模型代理”，不能简单把 full-access 映射过去（现有 preset 会把 full 映射成 `approval=never`）。

## 1. 范围与方法

本报告只覆盖“运行时与安全”，不重复 Bot/记忆/任务编排的产品论证（见 `docs/research/bot-memory-task.md`）。

术语：

- **tawcroot**：TAWC 的 seccomp `RET_TRAP` + 进程内 `SIGSYS` 处理（systrap）实现的免 root fake chroot，PRoot 的替代品。
- **AVF**：Android Virtualization Framework，用硬件虚拟化跑独立内核的 VM。
- **FGS**：前台服务（foreground service）。**Phantom process**：Android 12+ 对 App fork 出的非 App 进程的统计单位。
- **Direct 模式**：DSH Go 的“Node 在 Android 原生侧直跑、命令再进 guest”的实验启动方式，当前默认关闭。
- **guest**：tawcroot/PRoot 里的 Linux 用户态；“root”只是 faked root，不是 Android root。

方法：阅读 `/opt/dsh-go` 的 `boot-cache.mjs`、`direct/*`、`local-web.mjs`、`dsh-go-bridge` 及 `/opt/dsh` 的 sandbox 实现；阅读 sujinn 的 `sujinn-server`/`sujinn-adapters`/`sujinn-core`；使用本机 DSH Go 诊断（生成于 2026-12-27 17:57）。网页侧执行了 60+ 条搜索查询、30+ 次抓取；关键事实优先用官方文档与项目源码。未在真机上重新做安装、长稳、耗电和商店提审实验。

## 2. 现状与关键事实

### 2.1 运行路线对比

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| Termux/proot-distro 仍是最成熟的免 root 参考生态，但 Termux 主路线为了能执行私有目录里的二进制，长期停在 targetSdk 28；官方 APKLF（把可执行文件放进 APK 原生库目录）改造尚在推进。 | Termux 自己说明 targetSdk 28 是 W^X 绕过；targetSdk 29+ 的 `execve` 被禁；APKLF 需要把可执行文件放进 `nativeLibraryDir`。 | [S18][S19][S20] | 2024-11-11；访问 2026-12-27 |
| proot-distro 管发行版、PRoot 用 ptrace 翻译路径；能跑但不适合作为现代手机主引擎。PRoot 的性能开销被同生态项目描述为原生 5–10 倍；Android 17 上 UserLAnd 曾因 proot 不翻译 `execveat` 导致所有会话失败。 | PRoot 的机制与 fake root；Android 17 兼容 bug；tawcroot 项目文档对 proot 成本的测量/说明。 | [S20][S47][S24] | 2026-11-19；访问 2026-12-27 |
| UserLAnd 默认仍走 proot；2026-09 新增付费 VM 模式（AVF，需机型支持，另有 QEMU 回退）。VM 是高级选项，不是所有设备的能力。 | 官方博客与 FAQ：Standard (proot) 与 Virtual Machine (pro)；需设备 Android build 支持 AVF。 | [S22] | 2026-09-04 |
| Andronix 是 Termux/proot-distro 的安装器/桌面封装，自己不是自包含运行时。对 sujinn 没有运行时层面的可复用价值。 | 官方说明：依赖 Termux 和 PRoot。 | [S23] | 访问 2026-12-27 |
| **DSH Go 当前实际使用 tawcroot，而不是 PRoot。** 本机 2.3.3 在 Xiaomi/Android 17 上以 `libtawcroot.so` 启动 Ubuntu 24.04 + Node 24.22.3 + DSH 0.3.0-rc.2；冷启动引擎 3.0–4.2 秒。 | 诊断的 launch method、启动命令、`startup:` 行。 | [L1] | 2026-12-27 |
| AVF 提供独立内核和强隔离，适合 Docker/systemd 等，但第三方使用 `MANAGE_VIRTUAL_MACHINE` 通常需 ADB 授予；DSH Go 的 AVF 分支明确要 `pm grant`。不能作为普通用户默认路径。 | DSH Go AVF 发行说明；AVF 权限为签名/特权权限，可由 ADB grant。 | [S29] | 2026-11/12 |
| tawcroot 仍不是安全边界；它自己声明“不是 sandbox”，guest uid 只是兼容身份。它比 PRoot 快，但不会把 guest 变成受限进程。 | tawcroot 设计文档：无 PID/mount/user namespace；`set*id` 只是影子；guest seccomp 安装被 fake-accept。 | [S24] | 2026-12 |

### 2.2 后台与功耗限制

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| Android 12+（target 31+）不能在后台随意启动 FGS；例外包括用户可见交互、FCM 高优先级、精确闹钟、用户点击通知等。 | Android 官方限制与豁免清单。 | [S4] | 访问 2026-12-27 |
| Android 14+ 必须为每个 FGS 声明类型和相应权限；Play 还要求在 Play Console 声明用途并提供演示视频。 | FGS 类型文档；Play FGS 声明要求。 | [S3][S32] | 访问 2026-12-27 |
| Android 15（target 35+）对 `dataSync`/`mediaProcessing` FGS 设 6 小时/24 小时上限，到点回调 `onTimeout`；且不能从 `BOOT_COMPLETED` 启动 `dataSync` FGS。 | 前台服务超时；Android 15 FGS 变更。 | [S1][S7] | 访问 2026-12-27 |
| Android 16 下，即使 FGS 运行，由它启动的 JobScheduler/WorkManager/DownloadManager 作业仍受各自运行时配额；用户发起的数据传输作业豁免。 | Android 16 FGS/job 配额说明。 | [S2] | 2026-12-22 |
| Android 12+ 会把 App fork 出的进程记为 phantom；默认全系统阈值 32，超过即按 App 重要性裁剪；“背景 App 子进程过度用 CPU”每 5 分钟检查，可连同 App 主进程一起杀。cgroup 归属在 fork 时继承，`setsid`/双 fork/换进程都逃不掉。 | AOSP `PhantomProcessList.java` 源码分析；覆盖 Android 12–16。 | [S30] | 2026-11-15 |
| Doze/App Standby 会推迟后台 CPU、网络、闹钟；用户手动“电池优化不限制”可覆盖部分限制，但不改变 FGS 时长、phantom 和其他策略。 | 官方 Doze/App Standby 文档。 | [S9] | 访问 2026-12-27 |
| WorkManager 长任务超过 10 分钟必须借助 FGS；Android 14+ 精确闹钟默认拒绝，`SCHEDULE_EXACT_ALARM` 不再是预授权。 | WorkManager 长任务；Android 14 精确闹钟变更。 | [S10][S11] | 访问 2026-12-27 |
| DSH Go 自身默认“不保活”：`keepEngineInBackgroundDefault=false`；它检查电池优化、流量节省和通知状态。 | 本机诊断设置与日志。 | [L1] | 2026-12-27 |
| **结论：**sujinn 应默认“App 在前台/任务执行期间用 FGS，空闲 10–15 分钟停引擎”，不做 24/7 常驻；定时任务靠推送通知或用户打开，不承诺精确准点。 | 上述限制 + DSH Go 默认策略；这是产品决策，不是系统保证。 | [S1][S4][S9][S30][L1] | 2026-12-27 |

### 2.3 存储、targetSdk、打包与商店

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| Android 10（target 29+）禁止从可写 App 主目录 `execve`（W^X）；Termux 因此停在 28。TAWC 的 targetSdk 36 方案依赖 `libtawcroot.so` 从 `nativeLibraryDir` 启动、guest ELF 由用户态 loader + memfd 映射，而非对 App 数据文件做内核 `execve`。 | Android 10 行为变更；Termux 说明；TAWC Play 计划。 | [S6][S19][S24] | 2026-09-18（TAWC 计划）；访问 2026-12-27 |
| Google Play 自 2026-08-31 起要求新应用/更新 target Android 16（API 36）；target 35+ 的 App 还必须支持 16KB 页大小；不支持的更新到 2027-02-01 后不能发布。 | Play 目标 API 要求；16KB 页大小要求；TAWC Play 计划自检把“native libs 未 16KB 对齐”列为阻塞项。 | [S12][S8][S24] | 访问 2026-12-27 |
| DSH Go 公开构建仍 targetSdk 28（绕 W^X），以 APK 侧载/应用内更新为主；有 issue 指出直接升 target 会连带两个 FGS 崩溃。这不是 sujinn 可复制的新项目路线。 | DSH Go issue #364 与公开资料；侧载说明。 | [S27][L1] | 2026-11-02 |
| `/sdcard` 是 FUSE 共享存储：硬链接/符号链接通常不可用，且多数设备 noexec；DSH Go 曾因 `/sdcard` 硬链接失败导致媒体保存失败。 | DSH Go issue #2200；AOSP scoped storage/FUSE；Termux 执行问题。 | [S28][S17][S50] | 2026-11-28 |
| 访问整个共享存储需要 `MANAGE_EXTERNAL_STORAGE`；它是特殊 App 权限，Play 要求核心用途声明，其他文件访问需 SAF/MediaStore。SAF 的 URI 不能直接作为 Linux 路径，必须导入/复制。 | Android 所有文件访问权文档；Play 权限声明政策。 | [S13][S14] | 访问 2026-12-27 |
| 体积要按“内含 Linux”规划：DSH Go v1.0.8 APK 195.7MB，其中 rootfs 151.0MB；官方 README 建议预留约 1GB。华为应用市场 APK 上限 4GB，但体积/更新时间仍是体验与审核问题。 | APK 拆解 issue；README；Play 与华为大小限制。 | [S26][S25][S16][S34] | 2026-11-01/2026-10-13 |
| 从网络下载可执行代码在 Google Play 上受 Device and Network Abuse 政策限制；中国分发平台有热更新审核要求。若内置 Ubuntu 并开放 apt、运行时下载 rootfs/工具、或 App 自更新代码，审核风险显著。 | Play 政策；华为 AppGallery 3.9；TAF 325—2026；工信部信管函〔2023〕26号。 | [S15][S33][S36][S35] | 2026-12；2026-02-09 |
| 中国上架的材料因渠道而异：以小米为例，联网 App 要软著 + APP 备案，生成式 AI 还要安全评估或算法备案；华为等渠道对单机 App 的软著要求不同，但联网 App 的 APP 备案是共同门槛。苹果中国区也已要求 AIGC 声明/备案与安全评估。 | 小米应用资质 FAQ；苹果中国区 AIGC 合规报道；华为开发者问答。 | [S37][S38][S51] | 2026-01-30；2026-11-17 |
| **结论：**首版按“运行时随 APK 分发、禁 apt/禁自更新代码、更新走商店”设计；否则无法同时拥有商店分发、完整 Linux 和可维护的体积。 | 上述条款 + TAWC 的 Play 风险清单。 | [S24][S33][S36] | 2026-12-27 |

### 2.4 安全边界

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| PRoot 不是 sandbox：guest 程序就是 App uid 的普通进程，在 App 的 SELinux 域，没有 PID namespace；fake root 不提供真实权限。 | Termux Wiki；Locus 审计报告。 | [S20][S31] | 2026-11-01 |
| Locus（PRoot）实测可通过 `/proc/<App pid>/fd/<n>` 读到 App 的 SQLite 数据库；根因是 proot 对 `/proc/<pid>/fd` 不做规范化。采用 `PR_SET_DUMPABLE=0`、在 guest 隐藏 App 进程/binder、权限 HMAC 封存后缓解；仍明确“`/workspace`、`/tmp` 和所有 guest 进程互见，Linux 是一个信任域”。 | Locus `linux-isolation.md` 的攻击与修复记录。 | [S31] | 2026-11-01 |
| tawcroot 也明确“不是 sandbox”，不提供 PID/mount/user namespace；guest 内 seccomp 请求被 fake-accept；跨进程 `/proc/<pid>/*` 的 environ/cmdline 是内核真实值。它比 PRoot 对 `/proc` magic link 更保守，但不能当作安全边界。 | tawcroot overview/status。 | [S24] | 2026-12-19 |
| DSH 的 `read-only`/`workspace-write` 依赖 bubblewrap 或 Landlock；当前手机环境没有可用后端，DSH 会拒绝执行，绝不自动降级。 | 本机 DSH 的 `SANDBOX_UNAVAILABLE` 行为；`AGENTS.md`；DSH sandbox 源码。 | [L5][L6] | 2026-12-27 |
| DSH Go 的 agent hub 在 phone 模式对 ACP 后端把 `sandboxAvailable` 设为 false，并给 Claude CLI 注入 `IS_SANDBOX=1`（它以为自己处于沙箱）；phone 模式最多 2 个活跃会话、10 分钟空闲回收。这是“无沙箱 + 仅审批保护”的明确承认。 | `hub.js` 的 phone 分支。 | [L4] | 2026-12-27 |
| sujinn 现有 DSH 适配器只允许 `read-only`/`workspace-write`，且会把 DSH 的权限 preset 禁用；其 `permissionPresets` 把 `danger-full-access` 解析为 `approval=never`。因此直接改 full 会绕过审批，必须新增“移动权限档”。 | `launch.rs` 的 plugin 与 `Permission::sandbox_mode()`。 | [L7] | 2026-12-27 |
| sujinn 把文件密钥注入 DSH/worker 子进程环境；guest 内同 UID 可读 `/proc/<pid>/environ`。此外本地运行时令牌写在 0600 的 `run/sujinnd.json`，同一 UID 的 Agent 命令可读。0600 只能挡别的 App，挡不住 guest 内的 shell。 | `secrets.rs` 的 `environment()`；`main.rs` 的 runtime metadata；tawcroot 的 `/proc` 事实。 | [L8][S24] | 2026-12-27 |
| **Android App 的 UID/SELinux 沙箱才是真正的边界。** 一旦 agent 能在 guest 内执行命令，它就是这个 App；隔离必须靠“少给权限 + 控制工具面 + 不在 guest 放长期秘密”，而不是靠 PRoot。 | 上述证据综合。 | [S31][S24] | 2026-12-27 |

### 2.5 本地小模型 vs 云 API

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| 高端机上小模型可跑，但速度/延迟有限：Qwen2.5-1.5B 4-bit 在 S25 上生成约 34.5 tok/s，3B 约 18.5；Galaxy Z Fold6 上 Qwen3-4B 约 10.4 tok/s，Qwen3-8B 能跑但不可交互；手机内存与散热是硬约束。 | llama-droid 公开测试；pocket-llama 实测；8GB 手机可用内存约 5GB。 | [S45][S43] | 2025-12/2026-10 |
| 长上下文对本地模型尤其昂贵：iPhone 16 Pro Max 上 Qwen2.5-3B Q4，8521 token 提示的首 token 约 22.9 秒，生成约 21.7 tok/s。Agent 上下文通常远大于 1k token。 | toskar-core issue 的实测结果。 | [S44] | 2026-11-03 |
| 持续本地生成会触发热降频：中端机 5 分钟后降到起始速度的 52–56%；热到 40°C 后速度明显下降。 | `android-llm-bench` 的 2021 年手机实测摘要。 | [S42] | 2026-10-29 |
| NPU 的 prefill 很强，但 decode 常常不如 CPU；厂商 NPU 栈依赖 QNN/GENIE，模型/框架可移植性差。guest 里通常也没有 NNAPI/厂商 NPU 通道，实际主要走 CPU（个别 GPU/OpenCL 路径，需实测）。 | 移动 LLM 跨框架/后端测量论文；tawcroot 的 Android 设备限制。 | [S40] | 2026-07-06 |
| 云端 2026-12 价格：DeepSeek V4.1 Flash 输入缓存命中 0.02 元/百万 token（空闲）/0.04（高峰），缓存未命中 1/2 元，输出 4/8 元；1M 上下文。按 100k 输入 + 10k 输出估算，单次约 0.04–0.14 元（按缓存命中/未命中两端估算，未含多轮重试、思考输出与高峰加价），通常远低于本地推理的电池/散热/体验成本。 | DeepSeek 官方价格页；估算为示例，不是报价单。 | [S39] | 2026-12-14；访问 2026-12-27 |
| 本地模型的真实价值是“离线 + 数据不出机”，不是省钱；敏感文件可先在本地脱敏/摘要，再交给云模型规划，或在断网时做简单兜底。 | 移动端推理研究的动机（隐私/离线）；本地推理的客户端能耗通常高于远程取结果。 | [S41] | 2026-05-20 |
| 论文的结论是“小模型在质量、延迟、能量之间取中位 3B 最实用”，但并未说它能替代云模型做 Agent 规划；本地模型适合离线兜底、分类、ASR/脱敏、摘要等辅助环节。 | S25 Ultra 上 0.5B–9B 的能效/质量研究；结论为高端的 Qwen2.5-3B 甜点，中低端不可靠。 | [S41][S46] | 2026-05-20 |
| **结论：**首版云模型为主；本地模型只作为可选下载的“增强/离线”包，且默认不常驻。sujinn 的核心是本地执行与经验复用，不必绑定本地大脑。 | 综合上述；与 `bot-memory-task.md` 的“固定预算对比”一致。 | [S39][S41] | 2026-12-27 |

### 2.6 DSH Go 的实际实现

| 结论 | 证据 | 来源/路径 | 日期 |
| --- | --- | --- | --- |
| 运行态：App 2.3.3（Android 17/SDK 37，Xiaomi，16GB），运行时 `r17-dsh0.3.0-rc.2-node24.22.3-ubuntu24.04.5`；启动方式 `tawcroot`；目录在 `/data/user/0/io.github.ccch1mneyyy.dsh_app/files/runtime`。 | 本机诊断“环境/设置”与启动日志。 | [L1] | 2026-12-27 |
| 启动命令：`libtawcroot.so -s -r <rootfs> -b <dev-view>:/dev -b /proc:/proc -b /sys:/sys -b <empty>:/sys/fs/selinux -b <shm>:/dev/shm -b /system:/system -b /apex:/apex -b /storage/emulated/0:/sdcard -b /storage:/storage -- /usr/bin/env -i ... /bin/sh -c 'echo $$ > /tmp/dsh-web.pid; exec /usr/local/bin/dsh web ... --host 127.0.0.1 --port 3080 --no-open'`。 | 同一诊断日志。 | [L1] | 2026-12-27 |
| 环境被 `env -i` 清洗：只注入 HOME/PATH/LANG/TZ、npm 镜像、`UV_USE_IO_URING=0`、`NARB_DISABLE_NATIVE_CACHE=1`、`NODE_OPTIONS=--dns-result-order=ipv4first --max-old-space-size=2048 --import=/opt/dsh-go/direct/proot-dns.mjs`、`UV_THREADPOOL_SIZE=4`、`DSH_GO_RUNTIME_ROOT` 等；诊断中的 socket secret 打码。 | 同一诊断日志。 | [L1] | 2026-12-27 |
| DNS：App 监听 Android 网络变化，写 `/etc/resolv.conf`；Node 用 `proot-dns.mjs` 预加载，改成 c-ares 按 A/AAAA 分通道解析并监听 resolv.conf 变化，避免部分网络拒绝 AAAA 导致 A 查询一起失败；不走宿主 NSS。 | `direct/proot-dns.mjs`、`direct/dns.mjs`；诊断中的 resolv.conf 记录。 | [L3][L1] | 2026-12-27 |
| 启动 shim：`/usr/local/bin/dsh` 对 `dsh web` 预加载 `local-web.mjs`；`local-web.mjs` 先加载 `boot-cache.mjs`，再做 profile 迁移/加 bundle。boot cache 只缓存 `/opt/dsh/`、`/opt/node/`、`/opt/dsh-go/` 的只读启动探测，服务打印 `?token=` 后卸载。 | `/usr/local/bin/dsh`、`local-web.mjs`、`boot-cache.mjs`。 | [L2] | 2026-12-27 |
| Direct 模式（`direct/preload.mjs`、`paths.mjs`、`processes.mjs`、`modules.mjs`、各 provider）处理 Node 直跑时的路径映射、child_process 参数、模块身份/原生 addon 白名单、文件/技能 provider；但它不是当前 tawcroot 启动路径，当前为关闭状态。 | 诊断 env 只用了 `proot-dns.mjs`；DSH Go 文档称 Direct 默认关闭。 | [L1][L3] | 2026-12-27 |
| 监督：App 捕获 DSH 退出；日志显示“killed from outside; restarting in 5s”；启动时写 `/tmp/dsh-web.pid`；DSH Go 还记录电池优化/流量节省/通知状态。 | 诊断日志的 exit/restart 行与 settings。 | [L1] | 2026-12-27 |
| 运行时打包：rootfs 以 tar.xz 放在 APK assets（v1.0.8 拆解 151.0MB），首装可离线；更新需重新下载 APK/rootfs。Issue #685 提议拆出 rootfs 按需下载 + 增量更新，风险包括可执行代码分发与商店审核。 | `runtime/` 描述；APK 拆解 issue。 | [S26][S49] | 2026-11-01/2026-11-07 |
| 构建目标：公开构建 targetSdk 28、APK 侧载、应用内更新，不是 Play 配置；Android 8+、arm64/x86_64，无 32 位 ARM。 | DSH Go issue #364；README/下载页。 | [S27][S25] | 2026-11-02 |
| 手机桥：`hub.js` 识别 `DSH_GO_RUNTIME_ROOT`；最多 2 个活跃会话、10 分钟空闲；`phone-mcp.js` 用共享 abstract Unix socket，给外部会话 0600 token 文件的 stdio shim，工具超时 660 秒，屏幕文本按不可信数据处理，敏感操作走 App 原生确认。 | `hub.js`、`phone-mcp.js`。 | [L4] | 2026-12-27 |

## 3. 风险与限制

### 3.1 风险清单

| ID | 风险 | 严重度 | 证据 | 缓解 |
| --- | --- | --- | --- | --- |
| R1 | 没有内核级隔离：模型生成的命令与 App 同 UID，能读工作区外、共享存储（若授权）和 `/proc` 可见内容；Locus 已实测 PRoot 泄漏 App 数据库。 | 高 | [S31][S24] | 不暴露 shell；默认结构化工具 + 路径白名单 + 逐次审批；不用 `MANAGE_EXTERNAL_STORAGE` 默认；机密不落 guest。 |
| R2 | 密钥/令牌暴露：sujinn 把 API key 注入 DSH 子进程 env；本地 RPC token 写在 guest 可读文件；guest 内任何 shell 可读 `/proc` 或文件。 | 高 | [L8][L7][S24] | 原生侧 Keystore；模型网关代理按任务发短期令牌；本地 RPC 令牌不在 guest 持久化；敏感文件在 ACP 外由原生代理。 |
| R3 | 后台被杀：FGS 时长、后台启动限制、32 phantom、CPU 超限杀、Doze、OEM 电池策略。任务中断、重启后无法续跑。 | 高 | [S1][S2][S4][S9][S30] | 前台任务 + 通知 + START_NOT_STICKY；任务日志/幂等；退出码 137 快速重启有限次；不要承诺 24/7。 |
| R4 | 分发：targetSdk 28 不能上架；target 36 又必须声明 FGS 类型、16KB 对齐、AIGC/APP 备案。 | 高 | [S12][S8][S27][S37][S38] | 新项目直接按 target 36 做；先解决 FGS 和 16KB；准备软著/APP 备案/AIGC 材料；先跑渠道预审。 |
| R5 | 体积与更新：~200MB APK、~1GB 运行时；每次发版可能重下；运行时更新容易丢用户文件。 | 中高 | [S26][S25][S49] | 精简 rootfs；用户数据放 `$SUJINN_HOME` 并迁移；双槽回滚；确认商店分包/增量能力，不做运行时下载代码。 |
| R6 | 厂商兼容：ColorOS 安全组件对 proot 类工作区出现“恶意应用”误报；Android 17 的 proot execveat bug；不同 ROM 的 FGS/phantom/16KB 行为不同。 | 中高 | [S48][S47][S30] | 设备矩阵：Xiaomi/OPPO/vivo/华为/三星/Pixel；优先 tawcroot；保留 PRoot 仅老设备；OEM 安全弹窗的白名单指引。 |
| R7 | 本地模型：热、慢、占内存，长上下文首 token 20s+；NPU 不可移植；3B 级不一定撑得起复杂规划。 | 中高 | [S42][S43][S44][S40] | 云端主模型；本地仅可选/辅助；充电时使用；空闲卸载；不默认下载。 |
| R8 | 合规：联网 AI 需 APP 备案；AIGC 需算法/大模型备案和安全评估；调用第三方模型还要协议/备案号；本地小模型也不等于免除 AIGC 材料。 | 高 | [S37][S38][S35] | 上线前法务确认；模型/供应商材料；隐私政策/PIPL；不要在商店版使用“未被审查的模型/工具下载”。 |
| R9 | 许可证：DSH Go 是 AGPL-3.0；tawc/PRoot 是 GPL；DSH 本体 MIT；sujinn 仓库未见 LICENSE。直接拷贝移动端实现可能触发 copyleft。 | 高（若闭源） | [S24][S25][L1] | 先做许可证审计；只借鉴设计或重写；tawcroot/DSH Go 代码单独评估；保留 DSH 的 MIT 许可声明。 |
| R10 | 文件系统：`/sdcard` 无硬链接/符号链接、可能 noexec；大文件、断点、跨存储 rename 出错。 | 中 | [S28][S17][S50] | 工作区在 App 私有目录；导入/导出复制；不要对 `/sdcard` 做 git/npm/pip 工作区；展示明确的导入/导出进度。 |
| R11 | 审批绕过：sujinn 的 execute 自动允许表只检查命令前缀/链式符，不检查命令里的绝对路径；`cat /...` 等可自动放行。 | 高 | [L8]（`policy.rs`、`settings.rs`） | 手机版禁用自动允许的任意 shell；命令必须解析/限制参数和路径；或只暴露结构化工具；危险操作一律显式确认。 |
| R12 | 产品承诺：用户预期“关掉 App 也按时跑”；Android 无法保证定时唤醒与持续网络；中国厂商推送生态也不统一。 | 中高 | [S1][S4][S9][S11] | 文案与 UI 明确“打开 App 继续”；服务器定时 + 通知唤醒；接受延迟，不承诺精确准点。 |

### 3.2 不能做的事（Android 手机 + 非 Root + 商店 App）

- 不能做真正的 Linux root、Docker、systemd、mount、内核模块、任意命名空间；guest 的 root 是假的。
- 不能给每个任务提供 bubblewrap/Landlock 级别的隔离；同一 App UID 的 guest 程序共享权限。
- 不能从 `/sdcard` 直接执行程序；不要把 `/sdcard` 当开发工作区。
- 不能保证 24/7 后台运行、精确准点、关机/杀进程后自动续跑。
- 不能让用户“一键整理整个手机”而没有 `MANAGE_EXTERNAL_STORAGE` 或逐次 SAF 授权。
- 不能默认做无障碍操作其他 App、读通知/短信/通讯录；这需要高权限且平台/商店风险高。
- 不能同时承诺“完整 Ubuntu + apt 任意安装 + 商店上架 + 每次更新很小”。
- 不能在 Google Play 或中国商店里运行时下载 rootfs/可执行工具，也不能自更新 APK。
- 不能把 7B 级本地模型作为跨机型主 Agent；4B 级在高负载/长上下文下也不稳。
- 不能把 guest 用户账号当隔离边界；`su`/sshd/多用户都不是安全边界。
- 不能依赖 tawcroot/PRoot 的 `/proc` 隐藏作为安全保证；需要自己设 `PR_SET_DUMPABLE=0`、最小化 bind、外部密钥代理。
- 不能把 `:engine` 进程或第二 APK 当默认隔离方案（第二 APK 才是更强隔离，但会增加安装/同步成本）。

### 3.3 对当前 sujinn 的直接阻断点

1. **DSH 适配器只生成 `read-only`/`workspace-write`**；手机没有 bwrap/Landlock。按当前代码，DSH 执行类工具将 `SANDBOX_UNAVAILABLE`。要么增加“移动权限档”（DSH 层 `danger-full-access`，但审批必须保持 `ask`，由 sujinn 逐次决定；不能直接用现有 `danger-full-access` preset，因为它映射为 `approval=never`），要么手机版不开放 shell、只用结构化工具。DSH Go 的现成做法就是让模型逐条申请 `danger-full-access`、由 App 审批（本机 AGENTS.md），但 sujinn 已把权限切换关掉，需自己重做这一层。
2. **把 API key 通过 `Secrets::environment()` 交给 DSH**。在 guest 内同 UID 的 shell 可读 `/proc/<pid>/environ`（tawcroot 明确 environ 是内核真实值）。手机版应由 Android 原生层持有 key，DSH 只连本机模型代理，代理使用短期/按任务令牌。
3. **targetSdk 28 + 侧载**只适合内部验证，不是商店路线；sujinn 新 App 应从 target 36 起步，并同时处理 16KB、FGS 类型、AIGC/APP 备案。
4. **Unix socket 路径**：Android App 数据目录路径很长，sujinn 的 `$SUJINN_HOME/run/sujinnd.sock` 有超过 Unix 路径 108 字节上限的风险；DSH Go 用 abstract Unix socket 规避。手机版应使用 abstract socket 或 127.0.0.1 + 令牌，并处理 App 侧连接。
5. **每次执行都冷启动 DSH ACP**：`sujinn-adapters/src/dsh.rs` 明确“每次执行启动一个 DSH ACP 进程”。在手机上，DSH web 已需 3–4 秒，ACP 的冷启动尚未测；若每个子任务都启动一次，延迟和内存会很糟。应测 ACP 冷启动，并考虑常驻 ACP host/会话复用（`session/resume`）。

## 4. 建议架构与复用清单

### 4.1 推荐形态：一个 App，原生控制层 + tawcroot 内的 sujinnd + DSH ACP

```text
Android App（单对话 UI；可把引擎放 :engine 进程）
  ├─ UI / 通知 / 任务状态
  ├─ 原生控制层：账号、Keystore、模型代理、SAF、推送、热状态、权限弹窗
  ├─ FGS（用户任务期间）＋ supervisor（健康检查/退避/重启）
  └─ 本地 API（abstract Unix socket 或 127.0.0.1，单次令牌）
                    │  tawcroot（libtawcroot.so，nativeLibraryDir 启动）
                    ▼
guest：根文件系统版本槽（精简 Ubuntu/Debian；固定工具集，禁 apt/禁 shell UI）
  ├─ sujinnd（Rust）── ACP stdio ──> dsh --profile acp（Node，按任务或常驻）
  ├─ sujinn-mcp（只拿 agent 级令牌）／phone MCP（opt-in，原生确认）
  ├─ 任务工作区（导入/导出；默认不 bind /sdcard）
  └─ 经验/记忆/任务日志（放在 $SUJINN_HOME；跨运行时更新保留）
```

要点：

- **DSH 不跑 `dsh web`**，用现有的 ACP 适配器；避免 3080 端口和 Web UI，也避免在 UI 里暴露会话/项目。
- **不做运行时下载 rootfs**；运行时随 APK 分发，更新走商店。若商店体积实在不可接受，优先精简工具集，而不是下载可执行文件。
- **DSH 的权限档**：新增 mobile preset：DSH 侧 full-access 语义 + `approval=ask` + sujinn 自己的 `PolicyDecider`；默认不开放 shell。若目标是只做“3–5 类可验收任务”，用固定工具（文件、文档、表格、媒体、检索）比通用 shell 更符合产品定位。
- **模型调用走原生代理**：DSH 只看到本机 OpenAI 兼容端点；代理校验 App 登录、任务令牌、预算和审计。这样既隐藏 API key，也统一成本和 AIGC 责任边界。
- **引擎放 `:engine` 进程**：UI 进程与引擎进程分离，引擎死亡可重启而不丢 UI；这不是安全隔离（同 UID），但大幅改善崩溃体验。真正更强隔离的下一步是“伴侣 APK/独立 UID”，不建议首版做。
- **启动与引导**：App 打开 → 检查/解压运行时 → 启动 sujinnd → 按需启动 DSH ACP；首次任务前请求通知权限；用户不需要看到“引擎/宿主/会话”概念。

### 4.2 首次安装、更新、崩溃恢复、耗电、权限

**首次安装**

- 安装包按 150–200MB 级设计；rootfs 压缩包内置，首启解压到 App 私有目录，校验 SHA-256；预计需 ≥1GB 可用空间。解压前检查空间，解压中显示进度，失败可重试。
- 解压用临时目录 + 原子重命名；不要就地写版本目录。解压期间用 FGS 保证完成，通知里显示“正在准备本地环境”。
- 首次不下载本地模型；模型文件是可选数据包（Wi-Fi/充电时下载），推理引擎（如 llama.cpp）必须在 APK/rootfs 内，不能运行时下载。
- 版本槽命名带 rootfs+DSH+Node 版本；启动健康检查通过后再切为 active。

**更新**

- 代码/运行时只随商店 APK 更新；禁止 apt、禁止运行时拉 rootfs、禁止自更新 APK。用户数据、记忆、任务日志放 `$SUJINN_HOME`（用 App 私有 bind/持久目录），不随 rootfs 替换。
- 双版本槽：新槽解压/自检，旧槽保留；健康失败自动回退。更新前导出 schema 版本，迁移失败则停在旧槽并提示，不覆盖用户数据。
- 体积：优先做“精简 rootfs + 固定工具集”；不要在消费者版本提供 apt/终端。若以后要工具扩展，优先做商店管理的功能模块/资源包，并提前和渠道确认“Linux 二进制是否被视为可执行代码”。

**崩溃恢复**

- 原生 supervisor 监控 sujinnd 和 DSH；子进程退出记录退出码、PSS/RSS（DSH Go 诊断已有此类记录）；指数退避，10 分钟内连续失败 3 次停止，改为用户可见错误，避免电池/日志风暴。
- 任务用持久化 journal（步骤、输入摘要、产物路径、幂等键）；重开 App 后恢复“进行中”任务，不重复已确认的破坏性步骤。DSH ACP 用 `session/resume`；取消后等待结算再杀进程组。
- 每次启动清理上次遗留的 pid/socket；依赖 sujinn 现有实例锁；不要自动在开机时起服务。
- 解压/更新中断：保留旧槽；清临时目录；启动时检查 manifest/校验和，坏了就重建，不动用户数据。

**耗电**

- 只在用户任务运行期间持有 FGS；空闲 10–15 分钟停 DSH（可保留轻量 sujinnd，也可以全停）；默认不后台常驻。任务期间按需持 partial wake lock，结束立即释放。
- 用 `dataSync` 作为“本地文件处理/数据传输”类任务的 FGS 类型（6 小时/24 小时上限）；不要用 `mediaPlayback` 等不相关类型。超过 6 小时的任务不是产品目标；如需延长，只能让用户重新交互或改为前台操作。
- 监听系统热状态，过热时暂停/降级本地模型和重 CPU 任务；避免在任务里编译、`apt`、全盘扫描。Node 堆限制可参考 DSH Go 的 2GB；6GB 手机应更低并禁止本地模型。
- 本地模型只在充电/用户明确选择时运行，空闲卸载；不把它作为后台常驻服务。

**权限**

- 必选：`INTERNET`；`POST_NOTIFICATIONS`（Android 13+，FGS 通知也需可见）；`FOREGROUND_SERVICE` + 对应类型权限（如 `FOREGROUND_SERVICE_DATA_SYNC`）。[S5][S3][S4]
- 存储：默认只用 SAF 导入/导出到 App 私有工作区；仅当用户明确选择“允许访问整个手机存储”才引导 `MANAGE_EXTERNAL_STORAGE`，并在隐私政策中解释核心用途。Play 需声明；国内商店需资质/说明。
- 手机操控（无障碍/通知读取）不在 v1 默认请求；若做，必须逐次原生确认 + 不可信屏幕文本隔离，像 DSH Go 的 SafetyGate 那样。
- 不要请求：精确闹钟（默认不给、无必要）、开机自启、安装未知来源、读取所有应用、Shizuku/ADB 特权。电池优化只在用户明确需要长任务时引导到设置页，不默认弹窗。
- 诊断/日志默认脱敏，不收集文件内容；用户主动导出才包含设备信息。密钥只存在原生侧，不进 guest 文件/环境。

### 4.3 复用清单

| 可借鉴/复用项 | 来源路径 | 用法与注意 |
| --- | --- | --- |
| tawcroot 启动与 rootfs 布局 | [L1] `/opt/dsh-go` 当前启动；[S24] TAWC | 可借鉴：`libtawcroot.so` 放 nativeLibraryDir、rootfs 在 App 私有目录、固定 bind（/proc,/sys,/system,/apex,/dev 过滤、隐藏 `/sys/fs/selinux`、空 `/dev/shm`）、`env -i`。注意 GPL-3.0；PRoot 只做老设备 fallback。 |
| 启动 shim + profile 准备 | [L2] `/usr/local/bin/dsh`、`local-web.mjs` | 可借鉴：启动前迁移/锁定 profile；ACP 也要做，但 `local-web.mjs` 只针对 web，需改。 |
| boot cache | [L2] `/opt/dsh-go/boot-cache.mjs` | 可借鉴：缓存只读包树探测，打印 URL 后卸载；对 Node/DSH 冷启动有用。DSH Go 为 AGPL，若不能照搬，按思路重写。 |
| DNS 预加载 | [L3] `direct/proot-dns.mjs`、`direct/dns.mjs` | 高价值：c-ares 按 A/AAAA 分通道、resolv.conf 监听、无 host NSS；中文网络下可避免 AAAA 导致解析失败。需处理网络切换和清缓存。 |
| Direct 模式的路径/进程/模块边界 | [L3] `direct/preload.mjs`、`paths.mjs`、`processes.mjs`、`modules.mjs` | 当前未启用；如果未来做 Node 直跑，可借鉴路径映射和原生 addon 白名单；模块身份校验是降低插件/文件替换风险的好设计，不是沙箱。 |
| agent hub 的 phone 模式 | [L4] `hub.js` | 可借鉴：phone 模式 `sandboxAvailable=false`、`IS_SANDBOX=1`、maxLive=2、idle=10 分钟；把这些做成产品默认，而不是可选项。 |
| 手机 MCP 桥 | [L4] `phone-mcp.js` | 可借鉴：共享 abstract Unix socket、0600 token 文件、stdio shim、工具超时 660s；屏幕文本按不可信数据、敏感操作原生确认。sujinn 的 `sujinn-mcp` 已有 agent 级令牌，可复用其权限模型。 |
| 监督/诊断 | [L1] DSH Go 诊断 | 可借鉴：退出原因、启动耗时、PSS/RSS、FGS/电池/流量状态、脱敏日志；不要记录文件内容或模型密钥。 |
| sujinn 现有本地控制面 | [L7][L8] `sujinn-server`、`sujinn-core`、`sujinn-adapters` | 复用：loopback 默认、运行时令牌、实例锁、DSH ACP、`sujinn-mcp` 限制令牌、审批策略。必须改：移动权限档、密钥代理、abstract socket/短路径、会话常驻。 |
| DSH 本体 | [L5] `/opt/dsh`；DSH MIT | 复用 ACP/MCP/skills；不依赖 bwrap/Landlock。手机只跑 ACP，不跑 web。 |
| Android 原生能力 | 新写 | Keystore、账号/模型代理、SAF、FGS、通知、热状态、WorkManager（仅尽力而为）。这一层是真正的边界与责任层。 |

不建议复用：Termux app 的 targetSdk 28 模式；把 `/sdcard` 当工作区；DSH Go 的完整 Ubuntu/apt 面向消费者；AVF 作为默认；APK 内自带全量 Python/LibreOffice 等重工具（进程/体积/phantom 风险）。

## 5. 验证步骤

| ID | 验证 | 方法 | 通过/失败判据 |
| --- | --- | --- | --- |
| V1 | targetSdk 36 + tawcroot 能否跑 sujinnd + DSH ACP | 做两个构建（28/36），在 Android 10/12/15/17 各一台真机上用 `aapt dump badging` 验 target；从 App 启动 guest 执行 `/bin/true`、Node、`dsh --version`、`dsh --profile acp`。 | 36 构建能启动、能 exec guest ELF、能跑 ACP；无 W^X/SELinux 拒绝。失败则不能走商店路线。 |
| V2 | 16KB 页对齐 | `zipalign -c -P 16`；对 APK 内所有 `.so` 和 rootfs 中 ELF 做 `readelf -lW` 检查 LOAD 对齐；Android 15 16KB 模拟器 + 真机安装；验证 tawcroot/loader 使用运行时页大小。 | APK 可安装、无 16KB 兼容提示；rootfs 的 arm64 二进制可加载。 |
| V3 | 后台与 phantom | 30–60 分钟文件任务，熄屏；同时制造 >32 个子进程（脚本+转换工具）；高频 CPU；用 `dumpsys activity processes | grep -i phantom`、`device_config get activity_manager max_phantom_processes`、`settings get global settings_enable_monitor_phantom_procs`、`dumpsys activity services`、logcat 观察；对比 FGS 与普通后台。 | 在目标 ROM 上完成任务；被杀时能在重开后恢复；记录 phantom 阈值/CPU 阈值实际影响。若 FGS 仍被系统级 trim 杀掉，需要减少子进程或改任务设计。 |
| V4 | 无沙箱安全验证 | 在 guest 内以 Agent 身份执行：`ls /proc/<App pid>/fd`、读 App 数据库路径、`cat /proc/<DSH pid>/environ`、`cat /proc/self/../environ`；尝试读 `$SUJINN_HOME/secrets`、`run/sujinnd.json`、其他 App 私有目录；从另一个 App 连接 127.0.0.1:端口。 | 不得拿到 native 侧 key/数据库；本地 RPC 需令牌；同 UID guest 内可读的内容必须在威胁模型里明确接受。若无法满足，要把敏感物移出 guest。 |
| V5 | 密钥/模型代理验证 | 用假 key 构建；检查 DSH/子进程 env、guest 文件、日志、诊断；Agent 尝试调用代理超额/越权；断网/换网。 | guest 内无真实长期 key；代理只认 App 登录 + 任务令牌；预算/审计有效。 |
| V6 | /sdcard 与 SAF | 在 `/sdcard` 上创建硬链接、符号链接、执行脚本；大文件导入导出；任务中撤销存储权限；卸载/重装后数据。 | 失败路径有明确提示；工作区不依赖 FUSE 特性；撤销权限不崩溃。 |
| V7 | 首装/更新/低存储/中断 | 新装后首启解压；解压中断/杀进程/磁盘不足；更新到新 rootfs；迁移记忆；旧槽回滚；`$SUJINN_HOME` 是否保留。 | 无半装状态；可回滚；用户数据不丢；~1GB 检查准确。 |
| V8 | 崩溃恢复 | `am force-stop`/`am kill`/LMK 仿真/杀 DSH、杀 sujinnd/杀 App；熄屏长任务；重开；会话 resume。 | 不重复破坏性步骤；有限次重启；无无限 crash loop；用户看到明确状态。 |
| V9 | 耗电/热 | 30 分钟任务用 Battery Historian / `dumpsys batterystats`、`dumpsys thermalservice`；对比空闲、本地模型、云模型；熄屏 vs 亮屏；记录 mAh、温度、降频。 | 与基线相比可接受；本地模型默认不常驻；FGS 时长/唤醒锁符合设计。 |
| V10 | 商店与合规 | 小米/华为/OPPO/vivo/应用宝预审；准备软著、APP 备案、AIGC 材料、隐私政策、权限说明、FGS 声明/视频；检查是否触发“动态加载/热更新”问询。 | 取得明确预审反馈；无“动态执行/热更新”或 AIGC 缺材料的硬驳回。**不要把 Play 或某一家商店的通过当作普适。** |
| V11 | 本地模型辅助包 | 1.5B/3B/4B Q4；测首 token、tok/s、内存、温度、功耗；真实任务；与云模型对照。 | 只作为可选辅助；不拖垮主流程；默认不下载；不常驻。 |

建议验收线（需产品确认）：高端机冷启动引擎 ≤4s、中端 ≤8s；目标 ROM 上 30 分钟前台/FGS 文件任务成功率 ≥95%；无无限 crash loop；用户数据跨更新 100% 保留；guest 内不得出现真实 API key；默认不请求全盘存储/无障碍。**数字是建议，不是现有实测。**

## 6. 未验证

- tawcroot + targetSdk 36 + DSH ACP 的组合尚未在 sujinn 上实测；TAWC target 36 只是旁证，DSH Go 目前仍是 28。
- DSH Go 当前 App 2.3.3 的 targetSdk、精确 FGS 类型、是否 START_STICKY/是否持 wake lock，本机源码不可见；公开资料与 diagnosis 只能间接推断。
- FGS 状态下 phantom 的 CPU group kill 是否按“前台服务”豁免，需真机实验；系统级 32 的裁剪也可能误伤前台 App。
- 中国 ROM 的电池白名单、后台限制、安全组件对 tawcroot 的误报率，需要小米/OPPO/vivo/华为逐一验证；ColorOS 已有 proot 误报先例。
- tawcroot 对 App 原生进程（非 guest 进程）的 `/proc`/内存可见性是否达到 Locus 修复后的水平，没有独立审计；不能只信项目声明。
- 商店是否接受“APK 内置完整 Linux 用户态 + sujinnd”以及 AIGC 本地模型，需真实预审；本报告只能给材料清单和风险。
- DSH ACP 在 tawcroot 下的冷启动/内存/并发与 `dsh web` 不同；目前只有 web 的 3–4 秒数据。
- sujinn DSH 适配器的 `permissionPresets`/审批行为在手机 danger-full-access 情况下是否仍会发出 `session/request_permission`；需集成测试，不能只看 `sandboxAvailable`。
- 本地模型在 sujinn 的真实任务集上的规划质量、工具调用可靠性未测；只援引了通用基准/性能数据。
- 运行时体积：sujinn 真正需要的工具集大小未测；DSH Go 的 151MB 不能直接当 sujinn 预算。
- 耗电数字没有在 sujinn 上测；FGS 6 小时/24 小时、6GB 内存下 Node+DSH+工具的稳定性未测。
- Android 18/更后版本的 W^X、seccomp、phantom、FGS 政策会继续变化；2026-12 的结论需每季度复核。

## 7. 来源清单

**本地源码/诊断**

- [L1] `/root/.dsh/dsh-app/diagnostics.md`（DSH Go 2.3.3 运行时诊断，2026-12-27 17:57）；`/opt/dsh-go` 当前运行 rootfs。
- [L2] `/usr/local/bin/dsh`、`/opt/dsh-go/local-web.mjs`、`/opt/dsh-go/boot-cache.mjs`。
- [L3] `/opt/dsh-go/direct/preload.mjs`、`paths.mjs`、`dns.mjs`、`proot-dns.mjs`、`processes.mjs`、`modules.mjs`、各 provider。
- [L4] `/opt/dsh-go/dsh-go-bridge/lib/agents/hub.js`、`phone-mcp.js`。
- [L5] `/opt/dsh/node_modules/@deepseek-ai/dsh-sandbox/lib/index.js` 及 DSH sandbox/readme。
- [L6] `/root/.dsh/AGENTS.md`（本机无 bwrap/Landlock，需要 danger-full-access）。
- [L7] `/root/project/sujinn/crates/sujinn-adapters/src/launch.rs`、`lib.rs`、`dsh.rs`。
- [L8] `/root/project/sujinn/crates/sujinn-server/src/main.rs`、`policy.rs`；`crates/sujinn-core/src/secrets.rs`、`settings.rs`。

**Android 平台**

- [S1] [前台服务超时](https://developer.android.com/develop/background-work/services/fgs/timeout)
- [S2] [前台服务的变更（Android 16/15）](https://developer.android.com/develop/background-work/services/fgs/changes)
- [S3] [前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types)
- [S4] [从后台启动前台服务的限制](https://developer.android.com/develop/background-work/services/fgs/restrictions-bg-start)
- [S5] [通知运行时权限](https://developer.android.com/develop/ui/views/notifications/notification-permission)
- [S6] [Android 10 行为变更：W^X](https://developer.android.com/about/versions/10/behavior-changes-10)
- [S7] [Android 15 行为变更：前台服务](https://developer.android.com/about/versions/15/behavior-changes-15)
- [S8] [支持 16 KB 页面大小](https://developer.android.com/guide/practices/page-sizes)
- [S9] [优化 Doze 和 App Standby](https://developer.android.com/training/monitoring-device-state/doze-standby)
- [S10] [WorkManager 长任务](https://developer.android.com/develop/background-work/background-tasks/persistent/how-to/long-running)
- [S11] [精确闹钟默认被拒绝（Android 14）](https://developer.android.com/about/versions/14/changes/schedule-exact-alarms)
- [S12] [Google Play 目标 API 级别要求](https://developer.android.com/google/play/requirements/target-sdk)
- [S13] [管理存储设备上的所有文件](https://developer.android.com/training/data-storage/manage-all-files)
- [S14] [Google Play：MANAGE_EXTERNAL_STORAGE 政策](https://support.google.com/googleplay/android-developer/answer/10467955)
- [S15] [Google Play：设备与网络滥用](https://support.google.com/googleplay/android-developer/answer/9888379)
- [S16] [Google Play 应用大小限制](https://support.google.com/googleplay/android-developer/answer/9859372)
- [S17] [AOSP scoped storage / FUSE](https://source.android.com/docs/core/storage/scoped)
- [S18] [Termux on Google Play 构建说明](https://github.com/termux-play-store)
- [S19] [Termux APKLF / targetSdk 28 背景（NLnet 公告，2024-11-11）](https://termux.dev/en/posts/general/2024/11/11/termux-selected-for-nlnet-ngi-mobifree-grant.html)
- [S20] [Termux Wiki：PRoot](https://wiki.termux.com/wiki/PRoot)
- [S21] [Termux Wiki：termux-setup-storage](https://wiki.termux.com/wiki/Termux-setup-storage)
- [S22] [UserLAnd：Actual Virtual Machines（2026-09-04）](https://blog.userland.tech/2026/09/actual-virtual-machines-come-to-android.html)
- [S23] [Andronix：How to run Linux on Android](https://andronix.app/linux-on-android)
- [S24] [wmww/tawc](https://github.com/wmww/tawc)；[tawcroot overview](https://github.com/wmww/tawc/blob/main/notes/tawcroot/overview.md)；[tawcroot status](https://github.com/wmww/tawc/blob/main/notes/tawcroot/status.md)；[Play 计划](https://github.com/wmww/tawc/blob/main/plans/play-store.md)；[app/build.gradle.kts](https://github.com/wmww/tawc/blob/main/app/build.gradle.kts)
- [S25] [ccch1mneyyy/dsh-Go](https://github.com/ccch1mneyyy/dsh-Go)
- [S26] [DSH Go #313：APK 195.7MB / rootfs 151MB](https://github.com/ccch1mneyyy/dsh-Go/issues/313)
- [S27] [DSH Go #364：targetSdk 28 与 FGS 崩溃](https://github.com/ccch1mneyyy/dsh-Go/issues/364)
- [S28] [DSH Go #2200：/sdcard FUSE 硬链接失败](https://github.com/ccch1mneyyy/dsh-Go/issues/2200)
- [S29] [DshGo-avf（AVF 分支，需 pm grant）](https://github.com/nudtpc632/DshGo-avf)
- [S30] [DroidDeck：Android phantom process 限制（源码核对）](https://github.com/Droid-Deck/DroidDeck/blob/79dcd0ef3a35457cc5c8e10f0bea5aa7b527006c/docs/development/phantom-processes.md)
- [S31] [Locus：Linux isolation 审计与修复](https://github.com/springmusk026/locus/blob/main/docs/design/linux-isolation.md)
- [S32] [Google Play：前台服务与全屏 intent 要求](https://support.google.com/googleplay/android-developer/answer/13392821)
- [S33] [华为 AppGallery 审核指南 3.9（不下载/执行可改功能代码）](https://developer.huawei.com/consumer/en/doc/app/50104-03)
- [S34] [华为发布 APK：软件包大小 4GB 以内](https://developer.huawei.com/consumer/cn/doc/app/agc-help-releaseapkrpk-0000001106463276)
- [S35] [工信部信管函〔2023〕26号](https://www.gov.cn/zhengce/zhengceku/2023-03/02/content_5744106.htm)
- [S36] [T/TAF 325—2026 应用分发平台 APP 热更新安全审核要求](https://taf.net.cn/upload/AssociationStandard/TTAF%20325%e2%80%942026%20%e5%ba%94%e7%94%a8%e5%88%86%e5%8f%91%e5%b9%b3%e5%8f%b0APP%e7%83%ad%e6%9b%b4%e6%96%b0%e5%ae%89%e5%85%a8%e5%ae%a1%e6%a0%b8%e8%a6%81%e6%b1%82.pdf)
- [S37] [小米应用商店应用资质 FAQ（软著、APP 备案、AIGC 材料）](https://dev.mi.com/xiaomihyperos/documentation/detail?pId=2251)
- [S38] [IT之家：苹果中国区 App Store 新增 AIGC 合规入口](https://it.ithome.com/1/028/158.htm)
- [S39] [DeepSeek API：模型与价格](https://api-docs.deepseek.com/zh-cn/quick_start/pricing/)
- [S40] [Is Your NPU Ready for LLMs?（移动 LLM 跨后端测量）](https://arxiv.org/html/2607.05475v1)
- [S41] [Sustainability Is Not Linear（手机本地 0.5B–9B 能效与质量）](https://arxiv.org/html/2603.26603v2)
- [S42] [android-llm-bench（2021 手机热降频）](https://github.com/prashantksingh09/android-llm-bench)
- [S43] [pocket-llama（Galaxy Z Fold6，4B 约 10.4 tok/s）](https://github.com/RomanQuintero/pocket-llama)
- [S44] [iPhone 16 Pro Max Qwen2.5-3B 实测（长提示首 token 22.9s）](https://github.com/yeixio/toskar-core/issues/1076)
- [S45] [llama-droid（S25 上 1.5B/3B 本地速度）](https://github.com/InquiringMinds-AI/llama-droid)
- [S46] [Artificial Analysis：手机端小模型与推理基准](https://artificialanalysis.ai/articles/mobile-phone-intelligence-inference)
- [S47] [UserLAnd #2397：Android 17 proot execveat 失败](https://github.com/CypherpunkArmory/UserLAnd/issues/2397)
- [S48] [RikkaHub #1853：ColorOS 对 proot workspace 的安全误报](https://github.com/rikkahub/rikkahub/issues/1853)
- [S49] [DSH Go #685：rootfs 按需下载/增量更新提议](https://github.com/ccch1mneyyy/dsh-Go/issues/685)
- [S50] [StackOverflow：Termux 无法在 SD 卡执行程序](https://stackoverflow.com/questions/79258678/termux-why-cant-i-run-the-program-on-sdcard)
- [S51] [华为开发者问答：单机应用的备案/软著判断](https://developer.huawei.com.cn/consumer/cn/forum/topic/0203225539738472361?fid=0109140870620153026)

> 注：S16（Play 大小限制）、S34（华为 4GB）、S42–S46（本地模型/第三方基准）为渠道/第三方或单机实测，不能当作普遍保证；AIGC 备案/安全评估的具体材料要求随渠道与时间变化，上线前需法务和渠道确认。S18/S19 的 Termux Play/targetSdk 28 正在变化，若 2027 年 APKLF 落地，相关结论需重检。
