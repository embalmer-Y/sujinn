# 本地执行的资源成本怎么量、怎么算（cost-eval-device）

> 日期：2026-12-28（Asia/Shanghai）。只读调研，未改代码、未提交 git。覆盖 Android 设备侧执行/本地推理/OCR/Office 的资源计量、成本口径与 sujinn 的测量方案。
> 证据强度：**A**＝Android 官方文档/AOSP/仓库源码可直接核对；**B**＝论文、公开实测数据或第三方基准；**C**＝本文推算或未验证。
> 本报告没有在 sujinn 目标设备上新做实验；文中所有“通过标准”均为待校准目标。

## 0. 结论速览

1. **【A】行业没有“Android 每任务耗电/资源成本”的统一标准。** Android 只提供 per-UID（不是 per-task）的模型化 mAh、系统级电源轨和 CPU/内存/网络数据；任务级只能靠应用打点 + 受控窗口。相关标准是 AI 能效基准（MLPerf Power 的 tokens/J）和碳核算方法（ISO/IEC 21031 SCI、GSMM），都不是 App 任务成本标准。[S1][S16][S19][S20][S21]
2. **【A】能直接给数据的工具，粒度都小于“任务”。** `dumpsys batterystats`/bugreport 给 per-UID 估算；Perfetto `android.power`、Android Studio Power Profiler 给系统 rail（高精度 ODPM 基本仅 Pixel 6+）；Macrobenchmark `PowerMetric` 给受控 UI 场景的整窗能量（Pixel 6+，实验性）；Energy Profiler 是模型估算；Jetpack Microbenchmark 只测时间/分配；Simpleperf 只测 CPU 周期/时间；BatteryUsageStats/BatteryStatsManager 是系统 API，普通 App 用不了。**产品内能自采的只有 BatteryManager、PowerManager、ActivityManager、TrafficStats、/proc 等公开入口。** [S1][S5][S6][S8][S9][S10][S11][S13][S16][S28]
3. **【A/B】per-UID 的 mAh 不能直接写进“每任务成本”。** 它用 `power_profile.xml` 和设备活动时间做归因，是估算；短窗口受电量计取整、基线、屏幕、温度和充电影响。必须 A/B 对照、同一设备、相近起始电量/温度、扣同屏态同长度空闲基线，并重复。移动端 LLM 能量测量的 CI95 相对宽度在部分配置可 >100%。[S16][S17][S18]
4. **【B】本地 LLM 的能耗/延迟有量级数据，但设备差异极大。** 公开数据集：Pixel 8、llama.cpp、Qwen3 1.7B Q6，11,891 输出 token 耗 0.00227 kWh、用时 2,008 s、平均 4.06 W、CPU 80.6%，折合约 **0.69 J/token、5.9 tok/s**（本文由总 kWh/总 token 推算）。iPhone 17 Pro 上用 LiteRT/Core AI/MLX 跑 1.5B–4B int4，公开测试约 **0.146–0.324 J/token**，但以 1% 电量采样、单次误差约 ±12%。**不能把 iPhone 的 ANE/GPU 数字搬到 sujinn 的 tawcroot CPU 路径。** [S23][S24]
5. **【B】本地推理“每 token 比服务器贵”有实证。** 18 个模型配置/两种手机/服务器对照（2026-07 预印本）：移动端平均比批量服务器少 3× 能效；4-bit 是甜点，参数量影响最大；部分移动配置能量 CI 很宽；其 J/token 不含 prefill。**长上下文/多步 Agent 的 prefill 会更差**：Pixel 8 短提示 TTFT 0.48–1.41 s，但 8.5k 提示在 iPhone 上 Qwen2.5-3B Q4 的首 token 曾达 22.9 s。[S18][S30]
6. **【B】本地化不自动“环保/便宜”。** 同一论文估算移动端每 token 生命周期碳排为批量服务器的 5–7×，其中 84–90% 来自手机制造而非用电；持续推理 5 分钟后中端机性能可降到约 52–56%。本地化的正当理由是隐私、离线、数据不出机，不是绿色或省钱。[S18][S30]
7. **【C】本地执行的边际人民币成本可很小，但“电池口径”必须选。** 示例：5000 mAh/3.85 V/1000 次循环，1% 电量=0.19 Wh；电费≈0.00014 元；按换电池 150 元折旧≈0.0015 元；按整机 3000 元/1000 次循环≈0.03 元。两种口径相差约 20×。**“电费不能当零”，但也不能把用户电费和整机摊销算进 sujinn 的现金成本。**（C，基于 §3.2 公式）
8. **【B】Python/Node/OCR/Office 的本地成本主要是墙钟、内存、温升和可靠性，公开逐任务能耗数据很少。** On-device OCR：Tesseract 约 210–520 MB、0.6–1.5 s/页；ML Kit 约 50–130 MB、0.12–0.35 s/页。无头 LibreOffice 每次转换重新加载，第三方 Termux 组件安装后约 472 MB（全量 867 MB）；图片多的文档在 24.8+ 有内存随图片数增长的报告。[S26][S27][S32][S33]
9. **【A】长任务/后台不是免费资源。** Android 15 的 `dataSync` FGS 为 24 小时累计 6 小时；Android 12+ phantom 默认全系统阈值 32、CPU 超限可连 App 一起杀；Doze/App Standby 会推迟执行。熄屏能省显示能耗，但 FGS/线程/温控仍在；熄屏不等于深度休眠。[S30][S34]
10. **【C】建议：主指标是“每成功任务”的资源向量，而不是一个混合人民币数。** 平台现金账（云 API/重试/支持）用于定价；用户账（电量%/电池磨损/等待/发热）用于预算和体验；环境账（设备 embodied+用电）单独报。消费端展示“预计耗电 X%、约 Y 分钟”，内部保留 mAh、Wh、CPU-min、峰值 PSS、存储、网络、TTFT、P90 墙钟。**不要对外宣称“本地免费/绿色”。**

## 1. 范围与方法

### 1.1 覆盖与不覆盖

- 覆盖：Android 设备侧的任务墙钟、CPU 时间、电量/能量、内存、存储、网络、热、本地 LLM 的 TTFT/吞吐；本地 Python/Node/OCR/Office 转换的固定与变动成本。
- 不覆盖：云厂商内部成本、模型训练、整机 BOM、运营商流量资费。云数据中心能耗只进“环境账”，不进 sujinn 现金账。
- 边界：本报告里的“任务”指一个用户可见任务，含所有重试/失败尝试；“本地”指 App + guest 运行时 + 本地推理，不包括云端规划/模型。

### 1.2 术语

- **per-UID**：Android 按 Linux 用户 ID 汇总；一个 App 一个 UID，guest 进程也在同一 UID。**per-task**：一次任务窗口内的净增量；不是 Android 原生概念。
- **mAh / Wh / J**：1 Wh = 3600 J。手机电池常为 5000 mAh、3.85 V ≈ 19.25 Wh。
- **CPU-min**：CPU 核秒/60；不是墙钟。单核跑满 1 秒=1 CPU-s；4 核跑满 10 秒=40 CPU-s。
- **LOD**：可分辨下限。低于空载噪声/电量计取整的差异，应报“<LOD”，不是 0。

### 1.3 方法

- 检索/抓取 Android 官方文档、AOSP、Perfetto、AndroidX、论文与公开数据集、第三方实测，优先一手来源；关键数字带日期。
- 结论不把厂商自报或单一论文当作普适值；无法核实的写“未能核实”。移动端本地模型数据多为 2026 年预印本/公开数据集，样本与设备有限。
- 本机状态来自 `docs/research/deep-07-mobile-runtime.md` 与 `deep-05-cost-unit-economics.md`；未在 sujinn 上做真机功耗实验。

## 2. 工具与指标对照

### 2.1 工具

| 工具/接口 | 粒度 | 能回答 | 直接 per-task？ | 主要限制 |
| --- | --- | --- | --- | --- |
| `dumpsys batterystats` / bugreport | UID、组件、系统 | 估算 mAh、CPU、网络、WakeLock、job、alarm | 否；需按包/窗口切 | 模型估算，非硬件计量；需 adb；`--reset` 清历史；短窗口噪声大 [S1][S2][S16] |
| Battery Historian | bugreport 可视化 | 长时段事件与 WakeLock | 否 | 仓库 2022-12-29 归档、不再积极维护；旧容器/旧依赖；不适合精确能量 [S4][S16] |
| `dumpsys thermalservice` | 设备热状态/传感器 | Thermal Status、HAL 温度列表 | 否 | OEM 可能缺传感器或只给 severity；需 adb [S16][S29] |
| Perfetto `android.power` | 系统/电源轨 | 电池计数器、ODPM 累计能量 | 否（加业务 marker 后可归因系统窗口） | 电池计数器 Android 10+，分辨率因机；ODPM 基本仅 Pixel；USB 连接可能持 WakeLock [S5] |
| Android Studio Energy Profiler | App 估算 | CPU/网络/GPS 的模型化能量、系统事件 | 否 | 官方明确“不直接测量”，是用模型估算 [S8] |
| Android Studio Power Profiler | 系统 rail | ODPM 能量轨 | 否 | 高精度支持以 Pixel 6+ 为准；设备无 ODPM 时无等价估算 [S9][S16] |
| Macrobenchmark `PowerMetric` | 单次迭代/整系统 | 窗口内 power(µW)、energy(µWs) | 仅“测试窗口”；不是后台文件任务 | AndroidX 1.2.0+，实验 API；高精度需 Pixel 6+；整系统口径 [S6][S7][S16] |
| Jetpack Microbenchmark | 代码单元 | CPU 时间、分配计数 | 否 | 不测量能量/功耗；锁时钟需 root [S11] |
| Simpleperf | 线程/进程 | CPU 周期、执行时间、调用栈 | 否 | 只测 CPU 成本，不是能量；受调试/权限约束 [S10] |
| BatteryManager | 本设备 | charge counter、平均/瞬时电流、电量；电压/循环计数走电池广播 | 自采窗口 | 公开 API；分辨率/OEM 差异；需排除充电状态 [S13] |
| BatteryUsageStats / BatteryStatsManager | UID/组件 | 系统电池页同源归因 | 否 | 系统/特权 API；公开 SDK 的 android.jar 没有，网上“读自身 UID 耗电”的示例不可照搬 [S16][S28] |
| PowerMonitor（API 35） | 设备定义的 monitor | 开机累计 `uWs` | 自采窗口 | 设备可能不支持；monitor 由设备定义；AOSP 有最多 10 J 的有界随机化，短窗口不可用 [S16] |
| 外部功率计 / MELT | 整机 | 真能量、电流、时间线 | 实验室参考 | 昂贵、需自动化；USB 数据链可能阻止深度睡眠 [S17][S25] |

**结论：**per-process 的 CPU/内存/网络可以拿到；**能量只有 per-UID 或 system-level**；**没有任何现成工具直接给“per-agent-task energy”**。任务级必须由 sujinn 自己定义窗口和 marker。

### 2.2 建议的 10 个设备侧指标

| # | 指标 | 单位 | 采集方式 | 建议频率 | 注意事项 |
| --- | --- | --- | --- | --- | --- |
| M1 | 任务墙钟（分阶段） | ms | `SystemClock.elapsedRealtimeNanos()` 打点；queue/wait/run 分段 | 阶段边界 | `elapsedRealtime` 含深度睡眠；`uptimeMillis` 不含。冷启动、模型加载单列 |
| M2 | CPU 时间 | CPU-s / CPU-min | `/proc/<pid>/stat` 的 utime+stime（guest 进程树）；lab 用 `dumpsys cpuinfo`/Perfetto `sched` | 阶段边界 + 15 s | 不是能量；多核可 >墙钟；记录 guest pid 可见性 |
| M3 | 电量/能量 | mAh、Wh、J | `BatteryManager` charge counter（µAh）前后差；有 rail 时用 rail；电压取电池电压 | 起止 + 60 s | 净增量要扣基线；µAh 单位不代表 µAh 精度；需排除充电状态 |
| M4 | 电量百分比 | % | 起止 `BatteryManager` 电量 + 粘性广播 | 起止 + 10 s | 消费者只看这个；1% 取整，短任务不可靠 |
| M5 | 峰值内存 | PSS MB | `ActivityManager.getProcessMemoryInfo()` 或 `/proc/<pid>/smaps_rollup`（PSS）、`/proc/<pid>/status`（RSS）；lab 用 `dumpsys meminfo` | 10 s + 峰值 | 看 PSS 不是 RSS；共享页；必须看 OOM/被杀 |
| M6 | 存储增量/峰值 | MB | 工作区 `du`、`StatFs` 余量、阶段产物 | 起止 + 重阶段后 | rootfs/模型权重是固定安装成本，不按任务摊销 |
| M7 | 网络 | 字节、token | `TrafficStats` 按 UID；API 代理记录 tokens/cache/费用 | 起止 + 每 API 调用 | 本地执行应为 0；无线尾能耗不能按字节线性换算 |
| M8 | 热 | °C、Thermal Status、超阈时长 | `PowerManager.getCurrentThermalStatus()`、`getThermalHeadroom()`、电池温度 | 5–10 s | 同时记录环境温度、充电、屏幕；状态 0–6，≥3 为“严重”以上 [S12][S29] |
| M9 | LLM 首 token/吞吐 | ms、tok/s | App/代理记录 TTFT、prefill token、decode token 数 | 每模型调用 | 区分冷/热、prefill/decode、长短上下文；TTFT 含 prefill |
| M10 | 可靠性与接管 | 次、分钟、秒 | 成功/失败分类、重试数、FGS/WakeLock 时长、人工分钟 | 起止 + 事件 | 失败尝试同样计成本；FGS 被杀/重启要记录 |

**派生指标（不是第 11 个采集项）：** 每成功任务电量%、mAh、Wh、CPU-min、峰值 PSS、P90 墙钟、¥/成功任务。若只能保留 3 个：**成功率、净电量%、P90 墙钟**；再补峰值 PSS 防 OOM。

### 2.3 误差与注意事项

- **电量百分比/电池属性不是校准过的精密能量计**：百分比是取整值，短测试可能长时间不变或跳变；安时计的分辨率也因机型而异。短于 5–10 分钟的任务要批量测量或只报 CPU/墙钟。[S16]
- **三种能量口径不要混**：模型估算（BatteryStats/Energy Profiler）、电源轨/硬件计量（ODPM）、外部仪表。报告里必须写明依据；没有硬件计量时，绝对精度不能保证。[S16]
- **充电/USB 会破坏测量**：插电时电荷流入电池；USB 数据链可能持 WakeLock（即使熄屏也难以完全挂起）。实验室要断开 USB，或用可断电的 hub/外部仪表。[S5][S17]
- **屏幕、温度、起始电量都会改变结果**：亮屏等待的能量不可忽略（云任务也有）；固定同一屏态、亮度、起始 SOC、环境温度、网络。熄屏任务和亮屏任务分开建基线。[S18]
- **系统噪声与顺序效应**：关闭自动更新/云同步/无关账号；A/B 两组交替（ABBA）；先预热，确保 no background sync。只跑 A 再跑 B 会把温升/电量下降误算成差异。[S16]
- **per-UID 不是 per-task**：共享系统服务会被分摊进 UID/系统桶；目标任务的净增量要用同长度空闲基线扣除，并检查 Perfetto 中是否混入别的进程。[S16]
- **测量本身有开销**：高频读电流/电量、写日志、Perfetto 都会改变被测量；采样频率要压到 10 s 量级，并用 probe on/off A/B 估计开销。[S16]
- **本地 LLM 的 J/token 常不含 prefill/模型加载**：长上下文任务必须另记 TTFT、prefill token、冷启动；否则会低估。[S18]
- **移动端方差大**：论文中部分配置 CI95 相对宽度 >100%；6 次 trial 不够时不要下“省电/更耗电”的结论。[S18]

## 3. 本地 vs 云端的成本口径

### 3.1 三本账：先问“谁的、什么成本”

| 账本 | 谁付 | 应包含 | 不应包含 | 用途 |
| --- | --- | --- | --- | --- |
| 平台现金账（sujinn COGS） | sujinn | 云 API（输入/输出/缓存/重试）、服务器、存储、支持、人工 | 用户电费、用户手机电池磨损、用户等待时间 | 订阅毛利、定价、任务额度 |
| 用户总成本账 | 用户 | 订阅/任务费 + 本地电费 + 电池磨损 + 等待/被占用时间 + 流量/存储机会成本 | 云 API 的服务器电费（已打包在订阅/API 价中） | 定价接受度、电量预算、体验红线 |
| 环境账 | 社会 | 设备制造 embodied、设备用电、网络、云端设施用电/PUE | 现金价格 | 碳/水报告；不要用作定价或“绿色”营销 |

结论：**“把手机本地执行纳入”≠“把每度电折进 sujinn 订阅成本”。** 本地资源应在用户账和环境账里显式出现；平台账用“现金成本 + 每成功任务”计价。

### 3.2 公式

```text
Q_batt = 电池额定容量（mAh）；ΔQ = 任务窗口净放电（mAh，已扣同屏态同长度基线）
V = 平均电池电压（V，常用 3.85）
E = ΔQ × V / 1000                        （Wh）
电费 = E / η_chg × 电价(元/kWh) / 1000    （元；η_chg≈0.8）
电池磨损 = (ΔQ / Q_batt) × C_battery       （C_battery=换电池价/额定量）
整机磨损(敏感性) = (ΔQ / Q_batt) × C_device（C_device=整机价/额定循环；仅作情景）

每成功任务成本 = Σ(云API + 本地电费 + 磨损 + 人工 + 其他) / 成功任务数
                  ↑ 所有尝试（含失败/重试）都计入分子
CPU-min = CPU 核秒 / 60；可另报 CPU 利用率 = CPU 核秒 / 墙钟秒
```

- 云端 API 价格已包含提供商的数据中心能耗/摊销，**不要**再加 0.24 Wh 之类的云端用电到现金账；只在环境账加入。[S22]
- 云任务也有设备侧能耗：等待时亮屏、网络、CPU。论文中客户端等待占 Server(Batch) 环境影响的 48.3%，不能把云任务当“设备零耗电”。[S18]
- 固定安装成本（rootfs、OCR 语言包、模型权重）按安装/月摊销，不按任务计；见 §4.6。
- 用户时间的机会成本：记录“被占用分钟/等待分钟”即可；是否乘一个影子时薪是产品决策，不建议进公开定价。

### 3.3 算例：1%–30% 电量意味着多少钱

假设：5000 mAh、3.85 V（19.25 Wh）、1000 次循环、电价 0.6 元/kWh、充电效率 0.8、换电池 150 元、整机 3000 元。均为示例参数，需按机型和目标市场替换。

| 每任务电池 | 电费(元) | 电池折旧(元) | 整机折旧(元) | 合计(低–高，元) |
| ---: | ---: | ---: | ---: | ---: |
| 1% | 0.00014 | 0.0015 | 0.030 | 0.0016–0.030 |
| 5% | 0.00072 | 0.0075 | 0.150 | 0.0082–0.151 |
| 10% | 0.00144 | 0.015 | 0.300 | 0.0164–0.301 |
| 30% | 0.00433 | 0.045 | 0.900 | 0.049–0.904 |

对照（sujinn 云模型任务，I=20k、O=500、h=50%，2026-12-27 价）：DeepSeek-Flash 10 步 0.244 元、25 步 0.610 元；GLM-5.3-Flash 10 步 0.117 元、25 步 0.293 元。[S31]  
**读法：**5% 的本地任务（0.008–0.15 元/任务；若一次成功则等于每成功任务）与廉价云模型 10 步任务同量级；30% 的本地任务在高口径下可超过 25 步云任务。若换成“换电池”口径，本地电池成本只有上述的约 1/20。**这就是为什么必须公开口径，否则“本地任务成本”可以相差 20 倍。**

月度视角：60 个任务/月 × 每任务 5% = 3 个完整循环/月：电池口径约 0.45 元/月、整机口径约 9 元/月、电费约 0.04 元/月。60 个任务 × 30% = 18 个完整循环/月，电池口径约 2.7 元/月、整机口径约 54 元/月。**本地成本对平台是“无现金支出”，对用户是“可见电量 + 隐性设备折旧”。**

### 3.4 本地 LLM：可用数字与不要外推的地方

| 来源 | 设备/运行时/模型 | 实测/推算 | 注意 |
| --- | --- | --- | --- |
| 公开数据集（2026-03-18）[S23] | Pixel 8、llama.cpp、Qwen3 1.7B Q6；11,891 输出 token、2,008 s、0.00227 kWh；CPU 80.6% | **0.69 J/token、4.06 W、5.9 tok/s**（由总 kWh/总 token 与时间推算） | 单次报告；prefill/模型加载未单列；非 tawcroot |
| 第三方基准（2026-12-23）[S24] | iPhone 17 Pro、1.5B–4B int4、LiteRT/Core AI/MLX | **0.146–0.324 J/token**；用 1% 电量、600 s 任务，±12% | 有 ANE/GPU 优化；采样分辨率粗；不能搬到 Android CPU |
| 论文（2026-07-10，预印本）[S18] | Pixel 8、iPhone 14、18 个配置、A100 | 移动端平均比批量服务器差 3×；4-bit 甜点；参数量影响最大；部分配置 CI>100% | J/token 不含 prefill；跨平台绝对比较有方法学偏差 |
| deep-07 汇总 [S30] | 高端机 1.5B–4B | 约 10–40 tok/s；长上下文 TTFT 可到 20 s+；持续 5 分钟降频 52–56% | 不保证 7B/8GB 可用；tawcroot 主要走 CPU |

按 Pixel 8 的 0.69 J/token 外推（仅作量级）：1000 输出 token ≈ 690 J ≈ 0.19 Wh ≈ **1% 电量**（19.25 Wh 电池），耗时约 169 s；若平均功耗 4.06 W，连续推理 30 分钟 ≈ 2.03 Wh ≈ **10.5% 电量**。  
这解释了为什么本地 1–7B 应做**短辅助**（分类、抽取、摘要、脱敏、离线兜底），而不是长程主循环；长任务要么插电、要么限制 token/上下文、要么改云端。[S30][S31]

### 3.5 云 vs 本地：比较方法

1. **区分两种对比**：①同一模型配置在云/端跑（隔离执行位置成本）；②同一任务用不同模型（产品取舍，含成功率/质量/重试）。把二者混在一起，会把“模型更弱”误读成“本地更贵/更省”。
2. **用户视角**：云端任务付 API 费（由平台打包）+ 设备等待能耗；本地任务付电量/电池磨损 + 时间。两边都要算设备侧等待/亮屏能量。[S18]
3. **平台视角**：云端付 API；本地任务没有 API 费，但有端侧工程/支持/模型分发成本。用户电量不是平台现金成本。两者都按“每成功任务”聚合，失败也进分母。
4. **环境视角**：不能只说“本地无数据中心”。论文模型下移动端每 token 碳排为批量服务器的 5–7×，设备 embodied 占 84–90%；云数据中心的批量效率通常更高。谷歌 2025-08-22 报的“中位 Gemini 文本提示 0.24 Wh”是数据中心全栈口径，不是 sujinn 的 agent 任务，也不是本地手机口径，只能做量级参照。[S18][S22]
5. **质量调整**：本地模型若胜率/一次通过率低，重试和人工接管会把成本反超。先做同任务的成功率对照，再谈每 token 能量。

### 3.6 避免失真的检查表

- 不把电费写成 0；也不把电费算进 sujinn 订阅现金成本。
- 不用“整机价/任务”做默认定价；整机摊销只在用户/生命周期情景里给区间。
- 不把云数据中心 Wh 重复加进 API 价格；环境账单独列。
- 不只统计成功样本；失败、重试、人工接管都要计。
- 不把亮屏等待/网络尾能耗全算给模型；单独记屏幕、网络、CPU。
- 不用 1% 电量差给短任务下结论；低于 LOD 报“<LOD”。
- 不把“本地”写成绿色/免费；本地卖点是隐私、离线、数据不出机。

## 4. 建议的日志与实验方案

### 4.1 结构

- **原生侧 DeviceProbe**：开机/任务期采集 BatteryManager、PowerManager（热/屏/电源）、ActivityManager（内存）、TrafficStats、StatFs；按 `run_id` 打点。无需 adb。
- **guest/sujinnd 侧**：上报阶段耗时、子进程 pid 树、CPU 时间、本地模型 TTFT/prefill/decode/token、OCR/Office 页数/文件尺寸。
- **云端代理**：记录请求/响应 token、cache hit/write、模型版本、费用、网络字节；与 run_id 关联。
- **实验室侧**：同一 run_id 上叠加 Perfetto、`dumpsys batterystats`、外部功率计；仅 20–30% 子集，不默认开启。
- **原则**：不记录文件内容/文件名；只记大小、类型、哈希/数量；本地保留、用户可关；schema 版本化。

### 4.2 日志字段（示例）

```json
{
  "schema": "sujinn.run.v1",
  "run_id": "…", "task_id": "…", "task_family": "pdf_batch",
  "attempt": 1, "success": true, "failure_class": null, "human_minutes": 0,
  "start_elapsed_ms": 123000000, "end_elapsed_ms": 124800000,
  "wall_ms": 1800000, "queue_ms": 0,
  "phases": [{"name": "model_load", "ms": 1500}, {"name": "ocr", "ms": 900000}],
  "device": {"model": "…", "android": 17, "build": "…", "battery_mAh": 5000},
  "battery": {"start_pct": 62, "end_pct": 58, "charge_counter_uah_start": 3100000,
              "charge_counter_uah_end": 2850000, "voltage_v": 3.84,
              "temp_max_c": 38.2, "thermal_max": 2, "serious_thermal_ms": 0,
              "charging": false, "screen_on_ms": 0},
  "cpu": {"core_sec": 42.7, "util_avg": 0.71},
  "mem": {"peak_pss_kb": 812000, "oom_killed": false},
  "storage": {"workspace_bytes": 123456789, "free_bytes_min": 2100000000},
  "net": {"rx_bytes": 0, "tx_bytes": 0, "cloud_tokens_in": 0, "cloud_tokens_out": 0},
  "local_llm": {"model": "…", "prefill_tokens": 0, "output_tokens": 0,
                "ttft_ms": 0, "decode_tps": 0, "model_load_ms": 0},
  "cloud": {"model": "…", "cost_cny": 0.0, "cache_hit": 0.0},
  "probe": {"interval_s": 10, "power_monitor": false}
}
```

`success` 必须来自验收（文件可打开、schema/行数/合计、OCR 页数等），不能由模型自评；`attempt`/`failure_class`/`human_minutes` 让“每成功任务”不被成功样本美化。

### 4.3 采样频率

| 项 | 时机/频率 | 说明 |
| --- | --- | --- |
| 电量%、charge counter、电压、电池温度 | 起止 + 10 s | 活跃期 10 s；网络等待期不要 1 Hz 轮询；charge counter 可 60 s |
| 电流（若可用） | 5–10 s | 只作功耗曲线/峰值；积分不如 charge counter 可靠 |
| Thermal Status / headroom | 5–10 s | `getThermalHeadroom` 不要高于 1/s，否则可能返回 NaN [S12] |
| CPU 时间 | 阶段边界 + 15 s | 只读 `/proc`，开销低；guest pid 可见性先在目标机测 |
| PSS | 10 s | 峰值；同时用 `VmHWM` 校验 RSS 趋势 |
| 存储/网络 | 阶段边界 + 起止 | 重阶段（转换、模型加载）前后各一次 |
| LLM TTFT/token | 每次调用 | 冷/热、prefill/decode、上下文长度分开 |
| 实验仪器 | 仅实验子集 | Perfetto 电池计数 250 ms 是允许配置；生产不默认开 [S5] |

**probe 开销 A/B**：同一 30 分钟任务，probe 开/关各 5 次；若开 probe 后净电量差 >5%（或任务墙钟 >2%），降频/改为阶段快照。任何测量都必须比被测量更便宜。

### 4.4 对照实验

1. **预注册**：固定任务集（5 类 × 8–10 个）、成功验收、分析指标、重复次数、排除规则；不要看完结果再改阈值。
2. **设备**：至少低/中/高三档；至少 2 个 Android 版本；目标 ROM（含 Xiaomi）各一台；记录 build fingerprint、电池健康、容量。
3. **条件**：A=同长度空闲基线（FGS 开、引擎热）；B=纯云；C=本地执行（Python/OCR/Office）；D=本地 LLM 辅助；E=混合。需要时加“冷启动”和“模型加载”两档。
4. **环境**：断开充电；起始电量 50%±10%；静置 10 分钟；环境温度 25±3 °C；同一亮度/刷新率/网络/音量；关闭自动更新/同步；release 构建。
5. **顺序**：ABBA 交替；每次前恢复相近电量/温度；避免热状态跨条件污染。
6. **重复**：每条件 ≥5 次，建议 10 次；短任务合并 10 个为一批；报告 P50/P90、IQR、95% CI，不只报均值。
7. **外部验证**：10–20% 子集用 Monsoon/INA260 类仪表；另一子集用 Perfetto + bugreport，确认没有无关后台活动；核对 rail/仪表/电量计是否一致。
8. **统计**：任务级配对；CI 覆盖 0 时不下结论；报告失败样本与 <LOD 样本；不因显著性不足临时加任务。

### 4.5 建议通过标准（待首轮校准）

| 项目 | 建议目标 | 备注 |
| --- | --- | --- |
| 成功率 | 各类任务 ≥95%（按既有验收） | 能量预算不能牺牲正确性 |
| 30 分钟熄屏文件任务 | 净电量 ≤5%（5000 mAh 约 250 mAh） | 首版暂定；按中端机校准 |
| 本地 LLM | ≤1.5% 电量/1000 输出 token；TTFT ≤2 s（≤2k 提示） | 以 Pixel 8 量级为基线；长上下文单独评估 |
| 热 | 电池温度峰值 ≤42 °C；Thermal Status ≤3；状态 ≥3 累计 <5 分钟 | 长时间任务必看；≥4 需告警 |
| 内存 | 峰值 PSS ≤1.5 GB/任务类（可按类调整） | 另看 OOM/被杀 |
| 存储 | 可用空间 ≥500 MB；临时产物 ≤2× 输入或 ≤500 MB | 低存储机另测 |
| 可靠性 | 30 分钟内 FGS 不被杀；无 crash loop | >30 分钟或 >6 小时单独设计 |
| 测量开销 | probe 开/关能量差 ≤5%，墙钟差 ≤2% | 超过就降频 |
| 告警阈值 | 电池温度 ≥45 °C、Thermal ≥4、电量 <20% 且未充电、存储 <500 MB、任务 >预算 2×、FGS 重启 | 告警/暂停/降级，不是每任务精算 |

短任务（<5 分钟）不要按 1% 电量差验收；用“10 个一批”或只报 CPU/墙钟。若净增量低于实验 LOD，结论写“未检出差异”。

### 4.6 现阶段不必精算、只做告警/上限

- **固定安装体积**：rootfs（DSH Go 约 151 MB，APK 约 195.7 MB）、OCR 语言包、模型权重（按 Q4 估算 1B/4B/7B 约 0.7/2.5/4 GB）——报“安装大小/可用空间”，不按任务摊销。[S30]
- **空闲/后台耗电**：用同长度基线对比，只对“待机掉电速率 > 基线 2×”告警；不要每任务精确归因。
- **无线尾能耗**：按字节/时长/网络类型设上限，不折人民币；本地模型任务应为 0。
- **guest 内 per-process 能量**：不可直接取得；用 CPU 时间 + 阶段耗时代理，只用于优化热点。
- **NPU/GPU 能量轨**：tawcroot guest 通常拿不到厂商通道；现阶段不量，测 CPU/墙钟即可。
- **整机 embodied / 整机折旧**：放年度环境/财务摊销，不作每任务定价；需要时给情景区间。
- **低于 LOD 的短任务 mAh**：只报“<LOD”/批量均值。
- **用户时间**：记录分钟数，不必折成钱；是否 monetize 是产品决策。

## 5. 未验证 / 风险

1. **没有 sujinn 真机数据**：tawcroot 下 guest 的 `/proc` CPU/内存可见性、BatteryManager `charge_counter`/`current_now` 的精度、Xiaomi 热状态/温度字段、FGS 在 30–60 分钟任务中的存活率，都尚未验证。
2. **阈值未校准**：5%/1.5%/42 °C/1.5 GB 等是 v0 目标；必须用首轮实验改。
3. **BatteryStatsManager 的“公开 API”误解很常见**：类不在公开 android.jar；普通 App 不要依赖 `getBatteryUsageStats()`/`getConsumedPowerForUid()`；网上教程不可直接搬。[S28][S16]
4. **本地模型数字不能外推**：0.69 J/token 来自 Pixel 8、llama.cpp、1.7B Q6、单次数据；tawcroot CPU 路径、4B/7B、不同量化、不同上下文都会变。iPhone 的 ANE 数字尤其不能用于 Android。
5. **测量噪声**：论文移动端部分配置 CI>100%；我们的短任务/低差分也可能淹没在噪声里。必须报 CI、LOD，必要时延长或批量。
6. **成本口径之争未解决**：换电池 vs 整机更换的折旧差约 20×；本报告建议用换电池口径做定价、整机口径只做敏感性/环境账，但需要产品明确。电池退化还受高温/高 SOC/充电习惯影响，线性循环模型只是近似。
7. **云/端环境比较的口径不统一**：谷歌 0.24 Wh 是 Gemini 数据中心中位提示；“本地 5–7×”来自特定 18 配置、Pixel 8/iPhone 14、A100 假设；都不能直接作为 sujinn 的对外承诺。[S18][S22]
8. **OCR/Office/Python/Node 的逐任务能量数据不足**：本报告只有内存/时延/安装体积的公开数字；sujinn 的 Office 转换（尤其图片多文档）可能 OOM，需在目标机压测。[S26][S32][S33]
9. **测量本身会改变行为**：probe 轮询、日志、Perfetto 都会增加能耗；本文给的 10 s 间隔和 5% 开销线需要实测。
10. **日志隐私**：设备型号、build、电量、进程信息属于设备信息；不要在日志记录文件名/内容；保留期、用户关闭、脱敏需在实现前确认。

## 6. 来源清单

- [S1] Android Developers, `dumpsys`（batterystats per-UID / system 统计、Doze 测试）：https://developer.android.com/tools/dumpsys （访问 2026-12-28）
- [S2] Android Developers, Batterystats & Battery Historian 采集：https://developer.android.com/topic/performance/power/setup-battery-historian （访问 2026-12-28）
- [S3] Android Developers, Analyze power use with Battery Historian：https://developer.android.com/topic/performance/power/battery-historian （访问 2026-12-28）
- [S4] google/battery-historian：仓库 2022-12-29 归档（issue #157 / 仓库状态）：https://github.com/google/battery-historian （访问 2026-12-28）
- [S5] Perfetto, Power data sources（battery counters、ODPM、USB WakeLock）：https://perfetto.dev/docs/data-sources/battery-counters （访问 2026-12-28）
- [S6] Android Developers, Capture Macrobenchmark metrics（PowerMetric，Pixel 6+）：https://developer.android.com/topic/performance/benchmarking/macrobenchmark-metrics （访问 2026-12-28）
- [S7] AndroidX, PowerMetric API：https://developer.android.com/reference/androidx/benchmark/macro/PowerMetric （访问 2026-12-28）
- [S8] Android Developers, Energy Profiler（模型估算，不直接测量）：https://developer.android.com/studio/profile/energy-profiler （访问 2026-12-28）
- [S9] Android Developers, Power Profiler（ODPM）：https://developer.android.com/studio/profile/power-profiler （访问 2026-12-28）
- [S10] Android Developers, Simpleperf：https://developer.android.com/ndk/guides/simpleperf （访问 2026-12-28）
- [S11] Android Developers, Microbenchmark（时间/分配，不测能量）：https://developer.android.com/topic/performance/benchmarking/microbenchmark-overview （访问 2026-12-28）
- [S12] Android Developers, PowerManager（Thermal Status / Headroom）：https://developer.android.com/reference/android/os/PowerManager （访问 2026-12-28）
- [S13] Android Developers, BatteryManager（CURRENT_NOW/CURRENT_AVERAGE/charger 属性）：https://developer.android.com/reference/android/os/BatteryManager （访问 2026-12-28）
- [S14] Android Developers, TrafficStats（per-UID 字节）：https://developer.android.com/reference/android/net/TrafficStats （访问 2026-12-28）
- [S15] Android Developers, `dumpsys meminfo`（PSS）：https://developer.android.com/topic/performance/memory/guide/tools-overview （访问 2026-12-28）
- [S16] Gracker/android-internals-wiki, “Battery Historian 与功耗分析工具”（AOSP/AOSP-17 核对；BatteryStats 权限、ODPM、PowerMonitor 随机化、归因模型）：https://github.com/Gracker/android-internals-wiki/blob/master/src/part3-tools/ch15-other-tools/05-battery-historian.md （last_verified 2026-12-13；body 2026-12-17）
- [S17] AOSP, Measure device power（长时 A/B、同电量/同 fuel gauge、起止电量）：https://source.android.com/docs/core/power/device （访问 2026-12-28）
- [S18] Guégain & Coignion, *The Battery Price of edge AI: A study of the Environmental Impact of LLM Inference on Mobile Devices*, arXiv:2609.11940v1（2026-07-10；预印本；18 配置/Pixel 8/iPhone 14/A100）：https://arxiv.org/abs/2609.11940
- [S19] MLCommons, *MLPerf Power: Benchmarking the Energy Efficiency of Machine Learning Systems from µWatts to MWatts*（arXiv:2410.12032；HPCA 2025；1,841 结果/60 系统）：https://arxiv.org/abs/2410.12032
- [S20] ISO/IEC 21031:2024, Software Carbon Intensity (SCI) specification（2024-03 发布）：https://www.iso.org/standard/86612.html
- [S21] Guldner et al., *Development and evaluation of a reference measurement model for assessing the resource and energy efficiency of software products and components — Green Software Measurement Model (GSMM)*, FGCS 155 (2024)：https://www.sciencedirect.com/science/article/pii/S0167739X24000384
- [S22] Google Cloud Blog, *Measuring the environmental impact of AI inference*（2025-08-22；中位 Gemini 文本提示 0.24 Wh）：https://cloud.google.com/blog/products/infrastructure/measuring-the-environmental-impact-of-ai-inference
- [S23] Boavizta, `open_data_boamps` 数据集（2026-03-18 Pixel 8/Qwen3 1.7B Q6/llama.cpp 报告；`powerConsumption` 为总 kWh）：https://huggingface.co/datasets/boavizta/open_data_boamps
- [S24] john-rocky/apple-silicon-llm-bench（2026-12-23；iPhone 17 Pro，1.5B–4B int4，J/token，±12%）：https://github.com/john-rocky/apple-silicon-llm-bench
- [S25] Laskaridis et al., *MELTing Point: Mobile Evaluation of Language Transformers*, MobiCom 2024（Monsoon AAA10F 外部功率计/多手机/headless）：https://arxiv.org/abs/2403.12844
- [S26] Tat & Takgil, *Automated Expiration Date Extraction from Official Documents: A Real-Time OCR-Based Mobile System*, Gazi Univ. J. Sci. Part A 13 (2026), 1200–1223（Tesseract 210–520 MB/0.6–1.5 s；ML Kit 50–130 MB/0.12–0.35 s）：https://dergipark.org.tr/en/download/article-file/6079124
- [S27] unoserver 文档（无头 LibreOffice 每次重载；listener 模式降开销）：https://github.com/unoconv/unoserver （访问 2026-12-28）
- [S28] Stack Overflow, “Why is BatteryStatsManager.class Missing from android.jar…”（2025-03-30）：https://stackoverflow.com/questions/79544873
- [S29] AOSP, Thermal mitigation（thermal status 0–5/6、阈值语义）：https://source.android.com/docs/core/power/thermal-mitigation （访问 2026-12-28）
- [S30] 本仓库 `docs/research/deep-07-mobile-runtime.md`（2026-12-27；FGS 限制、本地 1–7B 速度/长上下文/降频、rootfs 体积）：/root/project/sujinn/docs/research/deep-07-mobile-runtime.md
- [S31] 本仓库 `docs/research/deep-05-cost-unit-economics.md`（2026-12-27；2026-12 价格表、I/O/缓存假设）：/root/project/sujinn/docs/research/deep-05-cost-unit-economics.md
- [S32] greyoak111/cccodroid-components PR #6（2026-10-15；Termux 无头 LibreOffice 精简安装约 472.4 MB、全量 866.7 MB）：https://github.com/greyoak111/cccodroid-components/pull/6
- [S33] LibreOffice Bug 172902（2026-07-28；图片密集文档 headless 内存随图片数增长）：https://bugs.documentfoundation.org/show_bug.cgi?id=172902
- [S34] Android Developers, Foreground service timeout（Android 15 dataSync 6h/24h）：https://developer.android.com/develop/background-work/services/fgs/timeout （访问 2026-12-28）

> 说明：S16 是 AOSP 核对过的第三方 wiki，用于补充 AOSP 细节；关键权限/接口结论已优先对照官方文档或源码线索，但未在目标机本地复跑。S18 为预印本，S24/S32 为第三方实测，S26 为单一论文；引用时应保留这些限制。所有价格、阈值、机型数据均需在 sujinn 目标设备与目标日期重新校准。
