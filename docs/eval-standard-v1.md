# 任务成本评估标准 v1（草案）

> 日期：2026-12-28（Asia/Shanghai）。适用：sujinn（手机本地单主 Bot、任务导向）。性质：草案，待产品/工程确认后再改代码。
> 依据：`docs/research/cost-eval-academic.md`、`cost-eval-observability.md`、`cost-eval-pricing.md`、`cost-eval-china.md`、`cost-eval-device.md`；以及此前的 `deep-00-synthesis.md`。
> 修订：2026-12-28 修正 ACP 用量口径——DSH ACP 只上报 `used/size`，不是 input/output/cache/reasoning 累计用量；v2 成本以云模型网关的按任务令牌用量为准。
> 修订（2026-12-29）：R0.1 起主预算改为**总 token**（`budget_tokens`），缓存命中率单列为诊断；货币/价格预算与 CPS 仍作成本会计和 R0 兼容，不再需要按峰谷价精确校准。详见 `docs/r0.1-protocol.md`。
> 一句话：**任务的价值单位是「被独立验收的成功任务」；成本的主数字是「每成功任务成本（CPS）」，同时必须报告「固定预算成功率（success@B）」；任何成本比较都要在同一模型、同一价格快照、同一预算、同一任务集和任务级统计下进行。**

## 0. 一页结论

1. **两个主指标，必须同表**：
   - `success@B`：在预算 B 内、验收通过的任务（run）比例。它是**统计主检验**，对 30–50 个任务更稳。
   - `CPS@B`：预算 B 下「全部花费 ÷ 成功任务数」。它是**经济北极星**，用于定价/毛利/回本判断。
2. **主口径是「全成本、含失败」**：所有失败、重试、预算耗尽、被放弃的步骤、记忆构建/维护、工具、人工、评测都要有归集；不能只统计成功样本。
3. **三本账分开**：任务/用量账（工程）、订单/支付账（财务）、结果/验收账（产品）；`success` 只由验收事件产生，不由模型自报。
4. **三个 scope 分开**：`product`（产品运行）、`memory_build`（记忆构建/维护）、`eval`（评测/评委）。默认 CPS 只算 product；另报含 `memory_build` 的全摊口径；eval 单列预算。
5. **成本是向量**：¥、token、墙钟、人工分钟、设备电量/CPU/内存/热、存储/网络。v1 原以**钱**为主预算；2026-12-29 起 R0.1 改用**总 token**为主预算，缓存命中率单列，钱/价格保留作成本会计和 R0 兼容。墙钟/电量/重试为 guardrail；纯本地任务改用时间/电量为主预算，并预先声明。
6. **Token 必须归一成互斥桶**：`input_uncached`、`cache_read`、`cache_write`、`output_text`、`reasoning`；`total` 为五者之和。不能把供应商的「input 含缓存 / output 含推理」直接相加。**DSH 的 ACP 当前只上报 `used/size`（上下文占用），不上报分项累计用量**；v2 设计用云模型网关的按任务令牌用量作为成本来源，不把 ACP 的 `used` 当总 token。
7. **价格表必须自持**：币种 CNY、微元整数（1 元 = 1,000,000 micros）、模型版本、生效日期、峰谷/缓存价、缓存写/存储；历史成本按当时价格固化，不用今天的价格重算。OTel GenAI 目前只有 token 约定、没有成本标准。
8. **行业现状**：Fin、HubSpot、Zendesk 等在做「按结果」定价（如 $0.99/outcome），但判定规则由厂商合同定义；FinOps 的 TCA/VEST 提供全成本框架；中国云平台账单只能到 API Key/空间/项目/成员，几乎没有「按成功任务」计费；Android 没有「每任务能耗」标准。**没有现成平台可以直接给 sujinn 一套「每成功任务成本」**，必须自建。
9. **评测规模**：40 个主任务 × 8 次 × 4 臂 = 1,280 次运行，约能检出 11pp；要检出 10pp 用 50×8（约 1,600 次）。只有 40×5 时只对 ≥14pp 下结论。任务级配对 bootstrap + 置信区间，不做单 seed 比较。
10. **本地成本不能写成 0，也不能只折成钱**：按 Pixel 8 的公开数据，1.7B Q6 约 0.69 J/token；1% 电量约 0.0016–0.03 元（换电池 vs 换整机口径差约 20×）。本地是用户账/环境账，不是平台现金 COGS；既不宣称「免费」，也不宣称「绿色」。

## 1. 市面主流方案与取舍

### 1.1 学术/基准（成本感知评测）

- **AI Agents That Matter**（2024/TMLR 2025）：准确率必须与成本联合评估；简单 retry/warming 可能比复杂 Agent 更优；复杂 Agent 可能贵 50 倍；SWE-Agent 有 $4/task 上限。→ 采用：成本-准确率联合报告、固定预算。
- **Cost-of-Pass**（ICLR 2026）：`C/R`（一次尝试期望成本 ÷ 成功率）是「每成功任务成本」的理论锚点；R=0 时为无穷。→ 采用：CPS 含失败；零成功任务单列；人类专家成本可作基线。
- **EMNLP 2026 / BCAS / ACL SRW**：固定预算/预算曲线；token 相等不等于钱/时间/电量相等。→ 采用：`success@B` + 多资源 guardrail。
- **HAL / SWE-bench / Terminal-Bench / Claw-SWE-Bench**：SWE-bench 2026 榜单有 `Avg. $`，Terminal-Bench 报告 COST/TOKENS；但 2026 年综述检查 17 个代表性基准，**0/17 报告完整、标准化的 run-cost 记录**。→ 采用其字段与统计流程，不照搬规模与领域。
- **成本测量的坑**：HAL 重算的已发表成本/标准化成本比：中位数 1.00、95 分位 5.00、最大 11.7 倍（缓存重复计数）；缓存断点可让同一矩阵便宜 3.4 倍；执行顺序可让成本变 1.75–3.82 倍；只报每任务成本可能与每成功成本反向。→ 采用：先固定价格表、日志口径、任务集、harness、顺序和预算，再比。
- **统计**：单次 pass@1 噪声 2.2–6.0pp；HAL 复核的 48 任务最佳分辨率下限约 12.5pp（80% 功效约 20.7pp）。→ 采用：40×8（约 11pp）/50×8（约 10pp），任务级聚类。

### 1.2 观测/评测平台

- **OTel GenAI** 目前定义 `gen_ai.usage.*`（input 含缓存、output 含 reasoning，另有 cache_read/cache_write/reasoning），但成本属性 PR 仍未合并；v0.1.0 的 26 个指标无成本指标。→ **必须自持价格表、自算成本**。
- 各平台（LangSmith、Langfuse、Braintrust、Helicone、Phoenix、Opik、LangWatch、Datadog 等）都能算 trace/session/user/tag 级成本；**没有平台原生定义「任务成功」**，也没有通用的「每成功任务成本」；LangSmith 2026-11 的 outcome 只面向编码 Agent（关联 PR）。
- 工具/API/检索、记忆构建、人工分钟、手机电量普遍不在平台成本里；评估/评委调用常被算成普通 LLM 调用，不区分 scope。
- **取舍**：sujinn 主系统用**本地 SQLite 账本 + OTel 兼容命名 + 自算成本**；开发机可选 Langfuse 自托管（MIT 核心，ClickHouse/Postgres/Redis）做人类看板；不把任何 SaaS 当「成功/成本」的事实源。→ 采用：`usage.recorded` + `task.outcome` 两个事件；预算/成功/成本都在本机。

### 1.3 定价与 FinOps

- 结果价示例：Fin $0.99/outcome（Voice $1.99，一次对话只计一次，48 小时规则，失败/默认转人工/流程失败不计）；HubSpot $0.50/已解决对话；Zendesk 起 $0.99/结果；Salesforce 按 action（20 credits ≈ $0.10）或对话 $2；Sierra 议价。→ **采用「每次尝试成本 ÷ 解决率」作为成本底线；定价可以按任务/结果，但内部按 CPS 核算。**
- FinOps：成本分配 → showback/chargeback → 单位经济 → 预算/预测；TCA（全成本 AI）把运行时、构建维护、团队 Agent 及人工/数据/审计纳入；VEST 0.3 用 `CostAndUsage → Telemetry → Task → Outcome → Value`。→ 采用：任务账本、用量账本、成本账本、结果账本；先 showback，不急于 chargeback。
- 财务现实：AI 功能目标毛利中位约 50%（SaaS 70–80%）；Anthropic 含算力毛利 42%（2026 Q3）；AI 应用退款中位 4.2%（峰值 16%）；iOS 中国区 2026-03-15 起标准抽成 25%（符合条件 12%）。→ 采用：退款计提不少于 5%、按 10–16% 压力测试；渠道/退款/人工/退款都进财务层，不混入工程层。
- 中国 C 端：9.8% 订阅付费率（T-ask 2026-03，n=2012）；付费者 44.7% 月付 30–100 元；按假设 60 任务/月，DeepSeek-Flash 模型成本 ¥58.6、50 元档约 −27%，GLM-5.3-Flash ¥28.0、约 +34%。→ 采用：不卖无限量；按任务/积分；30–50 元档只能用便宜默认模型；旗舰模型只做升级/复杂任务/企业。

### 1.4 中国平台

- 阿里百炼：账单可拆 API Key/业务空间/模型/输入输出/缓存/调用来源；分钟级出账；预算仅覆盖阿里直供按量模型。
- 火山方舟：用量 API + 分账到项目/标签/接入点；AgentSentry 只覆盖网关流量。
- 腾讯 CMR：按实例/API Key/用户组/标签；处理费对缓存/推理/工具 token 也计。
- 腾讯 ADP：PU 结算；智能工作台按任务运行分钟 25 PU/分钟（1 PU=0.001 元，即 0.025 元/分钟）——少见的任务形态，但不是「成功任务」。
- 百度千帆：2026-04-01 起成本拆分按自定义接入点、按月、延迟约 2 天，旧 AppID 成本拆分下线。
- Kimi/StepFun/讯飞/商汤/MiniMax：多按组织/项目/成员/API Key；Admin API 或团队能力需企业认证/定向 Beta。
- 标准：信通院 AIIA/T 0310-2026（Token 计量计费管理能力要求，2026-08-21）、AIIA/T 0308-2026（运营管理，2026-08-12）；国标《智能计算 词元服务 第2部分：计数规则》2026-11-30 立项（15 个月）；FinOps FOCUS 1.5 于 2026-12-03 批准（AI Model Billing、Requester Attribution）。
- 合规：修订《网络安全法》（2026-01-01）要求网络日志留存不少于六个月；AI 标识办法对无显式标识的导出要求留存相关日志不少于六个月；数据出境按阈值。
- **取舍**：本地代理是成本归因第一现场（product ledger）；云厂商用量 API 与账单/发票做三方对账（L1/L2/L3）；评测自托管在境内；不要把云账单直接当 C 端用户账单。

### 1.5 设备侧

- 没有 Android「每任务耗电」标准：`dumpsys batterystats` 是 per-UID 估算；Perfetto/ODPM 是系统级（高精度 ODPM 基本仅 Pixel 6+）；Energy Profiler 是模型；Macrobenchmark `PowerMetric` 是整系统测试窗口；BatteryUsageStats/BatteryStatsManager 不是公开 API。→ **必须 App 侧打点 + 受控窗口 + 基线扣除**。
- 公开实测：Pixel 8、Qwen3 1.7B Q6、llama.cpp：约 0.69 J/token、4.06 W、5.9 tok/s；iPhone 17 Pro 1.5B–4B int4 约 0.146–0.324 J/token；移动端平均比批量服务器差 3× 能效；持续推理 5 分钟后中端机降到约 52–56%。
- 成本应分三本账：平台现金账（sujinn COGS）、用户总成本账（电量/电池磨损/等待）、环境账（设备 embodied+用电）。→ v1 不把手机耗电折进平台现金成本；在用户/环境账单独报。

## 2. 定义

| 术语 | 定义 |
| --- | --- |
| 任务（task） | 一个用户可见的目标，有输入、交付物和验收标准；可包含多个子任务/步骤；对手机用户不暴露内部结构。 |
| 任务族（task family） | 可复用模板/经验的工作流类别，如「PDF 批量转换」「票据归档」。 |
| 尝试（attempt） | 对同一任务/子任务的一次执行（或一次重试）。 |
| run | 评测中的一次任务执行；= 一次尝试（若任务无重试）或一次重试中的一次；本标准的统计单元。 |
| 验收成功（accepted） | 独立验收器/用户确认通过；不是模型自报，也不是 HTTP 200/生成结束。 |
| 结果状态 | `accepted`（成功）、`partial_success`、`failed`、`cancelled`、`budget_exhausted`、`interrupted`。 |
| 成功判定依据（success_basis） | 写出依据，如 `all_subtasks_accepted`、`acceptance_script_passed`、`human_accepted`、`merged`。 |
| `product` scope | 产品运行成本：模型、工具、记忆读取/注入、重试、人工接管（如计入）、基础设施。 |
| `memory_build` scope | 经验抽取、维护、embedding、整合、清理的成本。 |
| `eval` scope | 评测/评委/人工抽检/评测基础设施/数据存储。 |
| 预算 B | 每任务的资源上限：v1 主预算为钱（CNY）；同时设 wall、token、retry、电量 guardrail。 |
| 成本单位 | CNY；内部整数 `micros`（1 元 = 1,000,000 micros），禁止用浮点元累加。 |

**默认成功口径（建议）**：评测任务由验收脚本/L1 检查 + 必要的人工抽检判定；产品任务用 `accepted`（当前可对应 `task.all_done`：所有子任务验收通过）。`merged` 单独作为交付状态记录，不影响 `accepted`；如果产品决定「必须合并才算成功」，用 `success_basis` 明示，不改变历史事件解释。**这是第一个待你确认的产品决策。**

## 3. 成本口径（钱与全成本）

### 3.1 必须计入的项

| 类别 | 必须计入 | 常见遗漏 |
| --- | --- | --- |
| 模型 | 未命中输入、缓存读、缓存写、输出、推理/思考 token；按调用用途分开 | 缓存读写、推理 token、重试调用、Lead 调用 |
| 记忆 | 检索/embedding/rerank、抽取、写回、压缩/维护、注入；构建成本按 U 摊销 | 抽取/维护调用、前缀缓存被破坏的额外成本、注入导致的额外步数 |
| 工具/环境 | 搜索/抓取、OCR、文档解析/转换、代码执行、VM/浏览器、存储、网络、外部 API | 工具结果回灌 context 的成本、失败/超时的工具调用 |
| 失败/重试 | 整任务或部分重试、超时、预算耗尽、取消、被放弃的中间步骤 | 只统计成功样本；用「已知答案就停」造成的乐观成本 |
| 人工 | 用户确认、接管、等待、专家复核、返工、客服 | 人工接管分钟；人类评委；等待 |
| 基础设施 | 云资源、存储、带宽、同步、监控、评测环境 | 过低的观测/日志存储费；开发机评测成本 |
| 设备（单列） | 电量 mAh/Wh、CPU-min、峰值 PSS、热/降频、存储、网络、TTFT、墙钟 | 手机耗电、后台/唤醒、下载/解压、用户等待 |
| 财务（单列） | 退款/补偿、渠道费、支付手续费、税费、CAC、坏账 | 把退款当 0；渠道费/人工不计入毛利 |

### 3.2 公式

```text
一次计算的成本：
C_all = Σ_calls(c_model + c_tools + c_memory + c_retry + c_human + c_energy + c_misc)

评测/任务（run）：
C_run(i,k) = C_all for 该次运行（含该运行内所有失败尝试；eval 单列）

主指标：
success@B = (1/nK) Σ_i Σ_k 1[accepted_ik = 1 且 C_run(i,k) ≤ B]
CPS@B     = (Σ_i Σ_k C_run(i,k) + K_build + K_maint) / (Σ_i Σ_k accepted_ik)
            （分子含所有 run 的花费；分母为成功 run 数；零成功时 CPS=∞，报「零成功任务」）

财务/产品口径（区分分母）：
CPS_task  = 期间全部 product 成本 / 至少一次验收通过的不同任务数
CPS_run   = 期间全部 product 成本 / 验收通过的 run 数
CPS_full  = (product 成本 + memory_build 摊销 + 评估/运营) / 成功任务数（全摊）

成本向量：
V_run = (¥, token_in, token_out, cache_read, cache_write, reasoning,
         wall_ms, human_min, mAh, CPU_min, peak_pss, thermal_max, storage_bytes)
```

- **预算 B**：用 20 个开发任务测无记忆的 P90 成本 × 1.5；同任务族的各臂用同一 B；同时设 token、时间、电量、重试上限。触顶且未验收算失败。报告 `success@0.5B / 0.75B / B / 1.25B` 的预算曲线。
- **边际 vs 全摊**：边际 = 只算本次运行增量；全摊 = 加 `K_build` 按预期复用次数 U 摊销（U=50/200/1000 做敏感性）。记忆回本点 `U* = K_build / (CPS_no_memory − CPS_with_memory)`（成本为负时无回本点）。
- **所有失败都进分子**；基础设施失败的排除规则必须预注册并保留原始记录。
- **同一任务多次成功**时 `CPS_run` 与 `CPS_task` 可能不同，报告必须注明分母；不能用「每成功任务成本」一个词同时指两种。

### 3.3 价格表

- 字段：`provider/model/model_version/effective_from/time_of_day/service_tier/currency/input_uncached/cache_read/cache_write/output/reasoning/tool_units/notes`。
- 默认 CNY；单位 `micros/1M token` 或等价整数；峰谷价/缓存写入/缓存存储/分档输入要显式写入。
- **历史价格固化**：每次成本事件记录 `price_table` 版本；历史金额不随新价格重算。
- 厂商提供的 `usage` 与本地计算成本都要能对账；差别记录在 `reconcile`（月度 L1/L2/L3）。
- **不按输入/输出比例估算 token 拆分**；上游只给 total 时标 `usage_split_known=false`，在报表中列为「未分项」，并推动适配器补全。

## 4. 指标字典

| 指标 | 定义/公式 | 单位/口径 | 备注 |
| --- | --- | --- | --- |
| success@B | 见 §3.2 | 比例（0–1） | 统计主检验 |
| CPS@B | 见 §3.2 | 元/成功任务 | 经济北极星；报边际/全摊 |
| pass@1 / pass^K | 每次平均 / K 次全部成功 | 比例 | 不混用；K 固定 |
| cost/attempt | 总成本 ÷ 总尝试数 | 元 | 诊断 |
| P50/P90/P99 成本 | 每 run 成本分位 | 元 | 重尾，必报分位 |
| budget_exhausted_rate | 触顶且未验收的 run 占比 | 比例 | 计入失败 |
| human_min / task | 人工接管/确认/返工分钟 | 分钟 | 可另按全负担时薪折钱 |
| cache_hit_rate | cache_read ÷ (input_uncached+cache_read+cache_write) | 比例 | 用供应商实际折扣算节省 |
| token split | 五个互斥桶及 total | token | 推理 token 单列 |
| retry_rate | 重试次数 ÷ 任务数 | 次数 | 重试成本进分子 |
| latency P50/P90 | 任务墙钟 | ms | 与 token 同表 |
| battery / task | 净 mAh/Wh 或 % | mAh/Wh/% | 用户账；单列 |
| CPU-min / task | CPU 核秒 ÷ 60 | CPU-min | 用户账/工程 |
| peak_pss | 峰值 PSS | MB | 防 OOM |
| memory_build_cost | 抽取/维护/embedding/整合 | 元 | `memory_build` scope |
| memory_injection_tokens | 记忆注入 token | token | 计入 product |
| harmful_memory_rate | 明确有害记忆应用次数 ÷ 注入次数 | 比例 | 安全门槛 |
| judge_cost | 评委/人工评分/评测基础设施 | 元 | `eval` scope |
| unit_margin | (净收入 − C_ops) ÷ 净收入 | 比例 | 财务层；净收入扣渠道 |
| price_floor | `P ≥ C_success/((1−g)(1−c))` | 元 | g=目标毛利，c=渠道率 |
| refund_rate / channel_fee | 实际/计提退款 ÷ 收入；渠道费 ÷ 收入 | 比例 | 财务层 |

## 5. 日志与事件（必须先做）

### 5.1 两个新事件

沿用现有 `events` 表（`ts/kind/task_id/subtask_id/data`），新增：

**`usage.recorded`**（每次计费调用一行，含失败；LLM、embedding、工具、图像/音频、评委都算）：

```json
{
  "schema_version": 1,
  "kind": "llm",
  "scope": "product",
  "call_id": "c_...",
  "attempt_id": "a_...",
  "trace_id": "task_t1:subtask_s2:a_...",
  "span_id": "s_...",
  "parent_span_id": null,
  "purpose": "act",
  "provider": "deepseek",
  "model": "deepseek-v4-flash",
  "model_version": "2026-12-27",
  "provider_request_id": "req_...",
  "usage": {
    "input_uncached": 18000,
    "cache_read": 17500,
    "cache_write": 0,
    "output_text": 420,
    "reasoning": 80,
    "total": 36000
  },
  "usage_split_known": true,
  "cost": {
    "currency": "CNY",
    "amount_micros": 123456,
    "source": "local",
    "price_table": "sujinn-prices-2026-12-27",
    "components": {
      "input_uncached": 44000,
      "cache_read": 70000,
      "cache_write": 0,
      "output": 8000,
      "reasoning": 1456,
      "tool": 0,
      "other": 0
    }
  },
  "status": "ok",
  "error_class": null,
  "retry_index": 0,
  "latency_ms": 8200,
  "started_at": 1798390000000,
  "ended_at": 1798390008200
}
```

**`task.outcome`**（任务终态/验收完成后只写一次；幂等）：

```json
{
  "schema_version": 1,
  "task_id": "t_...",
  "outcome": "accepted",
  "success": true,
  "success_basis": "acceptance_script_passed",
  "accepted_at": 1798391000000,
  "completed_at": 1798391200000,
  "attempts": 3,
  "subtasks": 5,
  "tokens": {
    "input_uncached": 0, "cache_read": 0, "cache_write": 0,
    "output_text": 0, "reasoning": 0, "total": 0
  },
  "cost_micros": { "product": 0, "memory_build": 0, "eval": 0 },
  "cost_currency": "CNY",
  "budget_exhausted": false,
  "failure_class": null,
  "human_min": 0,
  "wall_ms": 0
}
```

- `outcome` ∈ `accepted|failed|cancelled|budget_exhausted|interrupted`；`success` 仅 `accepted=true`。`success_basis` 必须写明。
- `usage.recorded` 的 `kind` ∈ `llm|embedding|tool|image|audio|judge|memory|other`；`scope` ∈ `product|eval|memory_build`。
- `purpose` ∈ `plan|act|verify|retrieve|extract|consolidate|judge|memory|other`。
- 工具事件：`kind=tool`、`tool_name/call_id`；`billable_units` 可填；失败工具也记录。
- 成本 `amount_micros` 为整数；`currency` 必填；`price_table` 必带；`source` 标 `provider` 或 `local`。
- **记忆注入的 token 计入 `product`**；抽取/整合/embedding 记 `memory_build`；评委/抽检/评测环境记 `eval`。记忆构建按 U 摊销，但不能当初视不存在。
- 观测/成本日志只存元数据（哈希用户/设备、模型、token、时间、状态）；**prompt/文件内容不放进成本事件**，如需要另存加密、限期、可删除的审计存储。≥6 个月留存要求按适用法规和用途确认。

### 5.2 与现有 sujinn 的差距（代码级核实）

| 现状 | 位置/事实 | 标准要求 |
| --- | --- | --- |
| 只存 token 总量 | `attempts.tokens`；`orchestrator.rs:3676` 用 `MAX(tokens)`；`dsh.rs:427` 取 ACP 的 `used`（上下文占用）作为 tokens | 分项桶 + 每次调用事件；停止用 `MAX(tokens)` 当预算依据 |
| 模型用量拿不到分项 | DSH ACP 只上报 `used/size`，不上报 input/output/cache/reasoning；Lead 还丢弃 Usage | 成本改用云模型网关的按任务令牌用量记录；BYOK/本地模型后续再加 DSH token-meter 插件与原生代理 |
| Lead 用量未计 | `lead.rs:396` `WorkerEvent::Usage { .. } => {}` | 记 `usage.recorded`（`scope=product`，`kind=llm`） |
| 记忆整合未计 | headless DSH 调用未记录 | `scope=memory_build` |
| 预算只有 token | `budget.task_tokens`/`budget.daily_tokens`，默认 0 | 增加 `budget.task_cost_micros`/`budget.daily_cost_micros`；token 保留为兜底 |
| 无成本/价格/交付状态 | 无价格表、无 `task.outcome`、无评测模块 | 新增价格表、`task.outcome`、评测/报表 |
| 成功口径 | 现有 `task.all_done`（全部子任务验收） | 以 `task.outcome` 为唯一成功事实源 |

> 2026-12-29 口径修订：R0.1/R1 任务预算统一为总 token（eval `budget_tokens`、
> 网关任务令牌 `budget_tokens`、engine `TaskBudget`）；`cost_micros` 继续用于
> 成本账、价格表与账单，不用于任务预算门控。上表“预算只有 token → 新增
> cost_micros 预算”的旧要求由本次修订取代。

> 兼容：保留 `attempts.tokens` 与 `worker.status usage` 旧事件，旧 UI 回退读取；新报表以 `usage.recorded` 聚合。**不要为了成本改 events 表结构**。

## 6. 评测协议

### 6.1 设计与样本量

- 主集 **40 个真实任务**（4–5 类，每类 8–10 个）+ 边界集 8 个（近迁移/远迁移/过期陷阱）；主集自然分布，边界集单报。
- 四臂（沿用 deep-00）：A 无经验、B 经验记忆（冻结，任务开头 top-k）、C 等预算多重试（最多 4 次新会话）、D 选择性注入。所有臂同模型、工具、验收、预算 B、单次步数；只改记忆块/门控。
- 主集每任务 K=8 次：40×8×4=**1,280 次**；要检出 10pp 用 50×8（1,600 次）。30×5 只适合探索。
- 20 个开发任务调 B；最终测试集只评估，不调参。经验集与测试集实例隔离；测试期间冻结记忆库，不允许验收标签写入。
- 设备：至少低/中/高三档各一台；记录 build/内核/Android 版本；VIP 模块关闭；环境、充电、电量、亮度、温度控制在协议内。

**R0 实现注记（2026-12-28）**：四臂已接入 `DshEvalBackend`。B 注入同任务族冻结库 top-2 卡片到任务提示；D 在同族且提示命中触发词时注入（当前为单轮 Worker 下的相关性门控近似，多轮/阶段切换门控待补）；C 使用同一任务工作区、最多 4 次新会话、共享任务预算，每次会话使用独立任务令牌并按网关用量累加成本；A/B/D 各 1 次会话。每次 run 记录 `attempts`，报告给 `worker_attempts` 与 `retry_rate`。I/O 顺序仍为 task→arm→repeat。测试集是 48 个任务；另有 20 个实例隔离的开发任务（`eval/suites/dev-20.json`，K=1）用于调 B 和构建候选经验库。正式 run 默认用 `validate_for_experiment` 要求启用卡片至少 2 次验证成功、有害率 <5%、有来源任务和最近验证时间；合成/候选库需 `--allow-unverified-experience`。冻结真实经验库已由 20 个开发任务构建（`eval/experience/r0-frozen-deepseek-v4.1-flash-1214-2026-12-28.json`；真实模型 B 臂 20/20 accepted 且都在统一预算内，5 张卡各 4 次 verified success）；统一 B 由开发任务 A 臂 P90×1.5 校准为 9200 micros。`eval/experience/smoke-synthetic.json` 仅用于管道联调，不能用于 R0 结论。40+8 正式 K=8 四臂运行已完成（1536 次真实模型运行；A/B/C/D success@B 65.9%/60.9%/66.4%/63.3%，主集无显著记忆收益；本地模型成本约 ¥15.20），报告见 `eval/reports/r0-2026-12-28-deepseek-v4.1-flash-1214/`。该轮 B 按谷时开发 A 臂校准但正式运行跨越峰时（430 个 accepted 超 B）；2026-12-29 已改用总 token 主预算（见下条），当前经验库不进入产品默认。

**R0.1 计费实现注记（2026-12-28，2026-12-29 更新）**：网关记录每次模型调用的开始时间戳并提供 `/v1/usage/calls`；eval 可逐调用按峰谷价累加实际成本，并可记录固定基础价 `base_cost_micros`。这些价格/成本能力保留作 R0 兼容和成本诊断。2026-12-29 的口径决定是：**R0.1 主预算改为总 token**，`budget_tokens` 由 dev-20 A 臂 `tokens.total` 的最近秩 P90×1.5 校准（当前 40305）；缓存命中率单列（dev A 0.9434），不是预算上限。报告新增 `success_at_token_budget`、`tokens_per_success_at_token_budget`、`token_budget_curve`、`token_budget_exhausted_rate`、`total_tokens`/token 分位、`total_token_usage` 五桶合计、token 配对比较；`primary_budget_unit` 和 `meta.json.budgets.primary` 标明 token 主口径。C 臂声明 token 预算时按累计总 token 决定是否继续（旧 suite 才沿用价格预算）。价格双预算（`budget_micros`/`base_budget_micros`、`base_pricing`）降级为可选的历史/诊断能力，不再要求峰谷覆盖的货币校准。协议见 `docs/r0.1-protocol.md`，任务审计见 `eval/task-audit-2026-12-28.md`。当前 token 候选 `eval/suites/r0.1-token-candidate.json` 修复 rs02/receipt/bd04 的验收与提示问题，但不是独立 holdout。报告新增 `retry_run_rate`=attempts>1 的 run 比例；原 `retry_rate` 保留“额外 worker 会话/任务”的含义。R0 冻结结果不变。

### 6.2 统计

- 分析单位 = **任务**；先按任务聚合 K 次，再做配对置换检验 / 任务级 bootstrap（≥10,000 次），报告 95% CI。
- 主检验：`success@B` 的 A vs C 或 B vs C（按假设预注册）；次：CPS；pass^K 与 pass@1 不混用；零成功任务单列，不把 ∞ 平均掉。
- 单个 seed/一次运行不可作结论；`temperature=0` 也有 run 间差异；报告 run 间方差。
- 不做「看起来赢了就停」；预注册；新增任务算新实验。

### 6.3 决策门槛（建议）

- 安全：0 严重事故；无未授权删除/外发；无真实密钥泄露；设备不 OOM/不无限 crash loop。
- `success@B` 95% CI 下限 > 0（或非劣 90% CI 下限 > −5pp 且 CPS 低 ≥15%）；`pass^K` 不显著更差；CPS 不升。
- 设备 guardrail：30 分钟熄屏文件任务净电量 ≤5%（首版暂定）；热状态 ≤3、电池温度 ≤42℃；峰值 PSS ≤1.5GB；P90 墙钟在预算内。若超限则降级/暂停。
- 新经验（技能）上线：至少 2 次独立 verified success；shadow 无回退；有害率 <5%；见 deep-00/记忆标准。
- 评测/评委：程序化验收优先；LLM 评委固定 rubric/prompt/版本，至少两次重跑，20% 人评；评委成本另算，不能进 product CPS。

### 6.4 报告模板

```text
请求：日期、任务集 n、任务族、模型/版本、harness 版本、price_table、预算 B、重试策略、设备
主表：Arm | runs | K | success@B (95% CI) | CPS@B (95% CI) | mean/P50/P90 cost | pass^K | human min | cache hit | battery %/task
成对差：success@B +__pp [CI]，置换 p=__；CPS ratio [CI]；零成功任务=__
预算曲线：success@0.5B/0.75B/B/1.25B
成本构成：模型__% / 工具__% / 记忆__% / 人工__% / 设备__% / 评测__%
失败分类：输入缺失/解析/校验/工具/认证/预算耗尽；总花费与平均
评测成本：actor + judge + 人工 + 基础设施（与 product 分开）
局限：价格日期、缓存、顺序、评委噪声、任务/设备外推
```

## 7. 设备资源（本地执行）

- **三本账**：平台现金账（sujinn COGS）、用户总成本账、环境账。v1 的平台 CPS 只含现金；设备资源在「用户账」和「环境账」报告。如设备由公司提供（工作手机），折旧/通信/MDM 进财务 COGS。
- **必采指标（建议）**：任务墙钟（分阶段）、CPU-min、净电量/能量（mAh/Wh）、电量百分比、峰值 PSS、存储、网络、热状态/温度、本地模型 TTFT/tok/s、FGS/唤醒/被杀/重试。
- **优先级**：1) 成功验收；2) 净电量百分比；3) P90 墙钟；4) 峰值 PSS/热；5) 其余作诊断。
- **方法**：同一设备、同屏态/亮度/网络/电量（50%±10%）、温度（25±3℃）、断充电、静置 10 分钟；A/B 基线；ABBA 交替；每条件 ≥5 次（建议 10）；短任务按批；报告 CI/LOD；probe 开销 ≤5% 能量、≤2% 墙钟。
- **工具**：原生侧 BatteryManager/PowerManager/ActivityManager/TrafficStats/StatFs；实验室叠加 Perfetto/dumpsys batterystats/外部功率计（仅 20–30% 子集）。Battery Historian 已归档，不作为新依赖；BatteryStatsManager 是系统 API，普通 App 不要依赖。
- **计算与口径**：`ΔQ(mAh)` 已扣同长度空闲基线；`E = ΔQ × V / 1000` Wh；电费 = E/0.8 × 电价；电池磨损 = ΔQ/额定容量 × 换电池价。**默认换电池口径，整机更换口径作敏感性**（约差 20×）。
- **不做**：不把电费写成 0；不把用户电费/整机折旧算进 sujinn 现金 COGS；不把云数据中心能量重复加进 API 价；不宣称本地「免费」或「绿色」；不用 1% 电量给短任务下结论（<LOD 就写未检出）。
- **不再精算**：rootfs/模型/OCR 语言包等固定安装体积按月/装机摊销；待机/后台掉电只做告警；无线尾能耗按字节/时长上限。

## 8. 财务与定价接口

- 财务层用 `C_ops`（模型+工具+人工+基础设施）和 `C_success`（+退款/补偿）；渠道费/CAC 在毛利以下单列。**不能把工程层 token 成本当财务成本。**
- 定价底线：`P ≥ C_success / ((1−g)(1−c))`（若 C 含退款）或 `P ≥ C_ops / ((1−g)(1−c)(1−r))`；g 目标毛利、c 渠道率、r 退款率。
- v1 建议：退款计提 5%，压力测试 10–16%；iOS 中国区标准 25%（符合条件 12%）；微信支付 0.6%；Android 抽成逐店确认。
- 50 元档示例（按 deep-05 假设的 60 任务/月、iOS 25% + 退款 4.2%，净收入约 35.9 元）：模型成本 ¥58.6 已亏损。30–50 元只能使用便宜默认模型 + 配额 + 重试上限；旗舰模型做升级/复杂任务/企业。
- B 端：按席位/组织 + 任务额度/服务包；从第一天支持对公/发票；按「结果价」只做窄任务与影子账单，先不要大规模上。
- 对外不卖 token，卖任务/额度/结果；不承诺无限量；不用 ARR/估值/公司自报解决率当单位经济证明。

## 9. 实施顺序与完成定义

1. **第 1 周**：确认本标准与三个决策（成功口径、主预算、设备折旧口径）；冻结价格表；确定 40+8 任务与验收脚本；建基线（无记忆 p0、步数、缓存、成本、电量）。
2. **第 2–3 周**：实现 `usage.recorded` / `task.outcome`；从云模型网关按任务令牌拉取 usage；Lead 与记忆整合计费；新增成本预算；成本/成功率视图；负控制测试。
3. **第 4–6 周**：跑 40×8（或 50×8）四臂；按 §6 报告；决定记忆/模板/路由。
4. **第 7–8 周**：设备侧真机测试（电量/热/后台/恢复）；价格与退款压力测试；合规/评测成本复核。
5. **可选**：Langfuse 自托管在开发机做人类看板；不接入手机生产路径。

**完成定义（v1）**：
- 100% 计费调用有 `usage.recorded`（含 Lead、记忆、失败调用）；`attempts.tokens` 保留兼容，但成本报表由事件聚合。
- `task.outcome` 是唯一成功事实源；所有任务终态有 outcome；幂等。
- 价格表带版本/生效日；成本为 micros；含 CNY；历史不重算。
- 有 `success@B`、`CPS@B`、P50/P90、预算耗尽、人工分钟、设备电量等视图。
- 四臂报告按 §6.4 输出；结论包含 MDE/CI/零成功/评测成本。
- 通过安全性/隐私审查（成本日志无 prompt/文件内容；密钥不入 guest）。

## 10. 待确认的决策与未验证项

**需你确认（建议）**：

1. **成功口径**：默认 `accepted`（全部子任务验收）作为成功，`merged` 另记；若要求「合并才算成功」，用 `success_basis` 参数化。**建议默认 accepted。**
2. **主预算 B**：云模型为主时用 **钱（CNY）**；纯本地任务用 **墙钟+电量**，预先声明。**建议 v1 以钱为主预算、墙钟/电量/重试为 guardrail。**
3. **设备折旧**：默认 **换电池口径 + 电费**，整机更换口径只作敏感性；不进入平台现金 COGS。**建议如此。**
4. **成本事件留存**：只存元数据；prompt/文件内容不入成本事件；审计/日志留存按适用法规与用途确认（≥6 个月可能适用）。**建议先按元数据 6 个月，内容另存、可删。**
5. **评测执行**：是否现在就实现事件/日志并跑评测；需要可用的模型 key 与真实任务样本（当前尚无真实端到端模型验证）。
6. **对外定价**：39/68/198 元与「按任务/积分」是否接受；是否先做 Android、邀请制、B 端/工作手机渠道。

**未验证**：真实成功率/步数/缓存命中/人工接管；平台账单与本地账本的对账（尚无真实账单）；SWE-bench `Avg. $` 与 Terminal-Bench COST 口径；各模型人民币价与峰谷价；中文文件/OCR 的失败率；真机 tawcroot 能耗/后台/热；Langfuse 自托管资源；合规路径。

## 11. 参考

- 五份成本调研：[cost-eval-academic.md](research/cost-eval-academic.md)、[cost-eval-observability.md](research/cost-eval-observability.md)、[cost-eval-pricing.md](research/cost-eval-pricing.md)、[cost-eval-china.md](research/cost-eval-china.md)、[cost-eval-device.md](research/cost-eval-device.md)
- 任务/评测前序：[deep-00-synthesis.md](research/deep-00-synthesis.md)、[deep-02-rigor-and-evaluation.md](research/deep-02-rigor-and-evaluation.md)、[deep-05-cost-unit-economics.md](research/deep-05-cost-unit-economics.md)、[deep-07-mobile-runtime.md](research/deep-07-mobile-runtime.md)
- 关键来源：AI Agents That Matter（arXiv:2407.01502）、Cost-of-Pass（ICLR 2026, arXiv:2504.13359）、EMNLP 2026 固定预算研究、HAL（ICLR 2026）、Six Pitfalls（arXiv:2612.15434）、OTel GenAI semconv、FinOps TCA/VEST/FOCUS 1.5、信通院 AIIA/T 0310-2026、Android 官方电池/功耗文档、Fin/HubSpot/Zendesk 结果价规则。
- 代码现状：`orchestrator.rs:3676`、`dsh.rs:427`、`lead.rs:396`、`lib.rs:41`、`launch.rs:124`、`policy.rs:274`、`secrets.rs`。

> 说明：本文件是标准草案，不构成法律、财务或税务意见；所有价格/法规/平台状态需在采购/上线前按官方页复核；所有阈值需用 sujinn 首轮实验校准。
