# 中国云厂商/AI 平台的成本观测、评测与治理工具

> **调研日期**：2026-12-28（Asia/Shanghai）。**范围**：中国云厂商、模型平台、运营商、开源可观测/AI 网关/工作流平台的 cost、usage、eval、FinOps 能力；与上一轮合规的关系。
> **前置**：`deep-00-synthesis.md`、`deep-05-cost-unit-economics.md`、`deep-08-trust-compliance.md`。**性质**：只读调研，未改 sujinn 代码、未下单。
> **方法**：检索/抓取 20+ 官方文档、计费页、标准与法规，优先官方原文；行业文章仅作实践佐证。价格与产品状态为 2026-12-28 访问时点，未在 sujinn 实测。
> **证据强度**：**强**＝官方计费/文档或法规原文、多源一致；**中**＝单一官方页、厂商自述或版本在预览；**弱**＝二手转引、推断或未能核实。

## 0. 结论速览

1. **中国主流平台能把成本拆到“API Key / 业务空间 / 项目 / 接入点 / 标签”，但默认拆不到终端用户；拆到“成员/个人”的能力集中在企业套餐或网关。** 阿里百炼账单维度含 API Key、业务空间、模型、推理类型、输入/输出、缓存、调用来源；火山方舟按项目/标签/接入点/配置分账；腾讯模型路由 CMR 可按用户组、API Key、BYOK、标签拆分；Kimi 按组织/项目/API Key，StepFun 按项目/成员，讯飞、商汤按成员/个人与应用；FastGPT 商业版按成员/部门/群组。**（强）**
2. **“per task / 按成功任务”在国内平台基本不是原生计费单位。** 腾讯云智能体开发平台的“智能工作台”按任务运行分钟计费（25 PU/分钟，1 PU=0.001 元，即 0.025 元/分钟）是少见的任务形态；平台普遍以 token、调用、并发、时长或套餐结算，没有平台替你计算“¥/成功任务”。**（强）**
3. **对 sujinn 最现实的组合是：原生本地模型代理（按任务/用户计量与预算）+ 云厂商用量 API/账单三方对账 + 境内自托管评测/账本；不要用平台账单直接做 C 端计费。** 本地代理同时解决密钥不进 guest 的问题（见 deep-07），并保存 task_id/user_id/模型/token/重试/验收字段；平台账单做月度成本和发票核对。**（强/中）**
4. **账单透明度有系统性缺口，必须做对账。** 典型：阿里百炼推理分钟级出账、预算只覆盖“阿里直供”按量模型，不含三方模型/训练/PTU/DTU；百度成本拆分自 2026-04-01 起改为“自定义接入点”粒度、按月汇总且延迟约 2 天，旧“应用 AppID”拆分已下线；Kimi 项目预算生效有延迟，“延迟期间产生的费用仍需支付”；火山方舟用量接口与控制台调用次数口径不同（error 状态处理不同）。**（强）**
5. **缓存、推理 token、工具 token 是成本差异的主要来源；网关/CMR/可观测还会另收一层费。** 腾讯 CMR 处理费按经过网关的总 token 计算，明确包含缓存读/写、推理/思考、工具调用 token；阿里 AI 网关 Serverless 另有请求数、数据处理量（0.037 元/GB/小时）、公网流量（0.8 元/GB）和长连接折算请求费；ARMS/CLS 按写入量或存储量收费。**（强）**
6. **平台内建评测是“模型/应用离线评测”，不是任务验收。** 阿里百炼提供裁判模型、规则和人工评估；火山方舟模型评测及 AgentKit 评测（Preview）；百度千帆“效果评测任务”可对应用/组件做裁判模型评分；腾讯 ADP 有应用评测且消耗 PU；华为 ModelArts 支持规则/大模型评测。评测本身会产生被评测模型推理费、裁判模型 token 费和存储费，需计入评测预算。**（强）**
7. **2026 年国内已出现 Token 计量计费标准，但仍是行业技术规范/在编国标。** 中国信通院 2026-08-21 发布《人工智能词元（Token）计量计费管理能力要求》（AIIA/T 0310-2026），覆盖计量、计费、用量、账单、账户、交易审计；2026-08-12 发布运营管理能力要求（AIIA/T 0308-2026）；国标项目《智能计算 词元服务 第2部分：计数规则》于 2026-11-30 立项，周期 15 个月。国际侧 FOCUS 1.5 于 2026-12-03 批准，加入 AI 模型计费与请求者归因；OpenTelemetry GenAI 语义约定用 `gen_ai.usage.*` 记录 token。**（中强）**
8. **小团队/个人主要卡在：企业认证、Admin API、按成员/项目的用量、月结/专票、专用网关最低费，以及多租户商业许可。** 阿里 AI 网关 Serverless 标准版 0 元起步、按量计费，降低了门槛；但企业级审计/成员管理/专票/月结普遍需要企业认证或合同；Dify/FastGPT 社区版对“多租户 SaaS”有附加许可限制，FastGPT 的按成员/部门用量属商业版能力。**（强/中）**
9. **合规会直接改变成本日志的设计。** 修订后的《网络安全法》（2026-01-01 施行）要求网络日志留存不少于六个月；《人工智能生成合成内容标识办法》第九条对“不添加显式标识”的导出要求留存相关日志不少于六个月。把含用户标识或 prompt 的日志送到境外可观测 SaaS，会触发数据出境判断（非敏感个人信息 <10 万人可免申报；10–100 万人需标准合同/认证；≥100 万人或敏感个人信息 ≥1 万人需安全评估；敏感个人信息不足 1 万人也需标准合同/认证）。**成本日志应最小内容化、境内自托管、按用途分层留存。**（强）
10. **运营商/工作手机渠道已把 token 做成“水电气”式计量，但企业采购仍要求合同、发票、数据归属与审计。** 中国移动 MoMA 提供统一网关、智能路由、缓存/压缩、流式计量；Token Plan 团队套餐含 50 亿 token/月、50 个 API Key 的分配与明细查询；中国电信“星辰 TokenHub”统一 token 计量计费，地方创新券可抵扣 token 费；工作手机（如深兰 Wowoker）按企业规模/调用量分档，强调数据加密留存与远程锁定。**（中）**

## 1. 范围与方法

- **纳入**：阿里云（百炼/PAI/ARMS/云监控/AI 网关）、火山引擎方舟/AgentSentry/AI 网关、百度千帆、腾讯云 CMR/ADP/TI-ONE/CLS、华为 ModelArts/MaaS、智谱、月之暗面、阶跃星辰、MiniMax、商汤、讯飞、三大运营商模型平台；开源 Langfuse、Higress、APISIX、Kong、New API/One API、Dify、FastGPT。
- **“成本能力”定义**：① token/调用/时长计量；② 账单与用量 API；③ 归因粒度；④ 预算/限额/路由/缓存；⑤ 评测；⑥ 自托管/部署门槛；⑦ 发票/对公。
- **不纳入**：具体模型的智能水平比较；未公开的内部计费规则；sujinn 的真实账单（尚未产生）。
- **证据处理**：官方页优先；同一事实若只有二手来源，标注“二手/未能核实”。所有价格为访问时点值，采购前需复核。

## 2. 平台能力对照表

> 读表：**成本归因**指平台账单/用量能直接拆到的维度，不等于终端用户；**评测**指平台内建离线评测，不是任务验收；**部署**写“是否需要企业认证/最低消费/可否自托管”。价格单位均为人民币，特别注明除外。

### 2.1 云厂商与模型平台

| 平台 | 成本/用量归因 | 评测 | 计费/部署门槛 | 来源 |
| --- | --- | --- | --- | --- |
| 阿里云百炼 | 账单按 API Key、业务空间、模型、推理类型、输入/输出、缓存、调用来源拆分；用量按业务空间统计；账单分钟级出账（推理约 2–10 分钟）；预算可按账号/空间/Key | 模型评测：裁判模型（数值/分类）、规则评估、人工评估；内置基线；评测费=被评测模型推理+裁判 token | 按 token 后付费为主；预算仅覆盖“阿里直供”按量模型；企业级发票/合同走阿里云 | [1][2][3][9] |
| 阿里云 ARMS / AI Agent 可观测 | LLM 调用链、会话、用户、Token（输入/输出）、Trace/Session 维度；可看模型消耗 | 不提供任务评测；用于观测/排障 | 按写入可观测数据量计费；指标 25GB、链路 25GB/月免费，指标存 90 天、链路 30 天；智能分析另计 | [4][5] |
| 阿里云 AI 网关 | consumer/消费者、会话级用量与耗时、Token 配额、消费明细导出；模型/会话归因 | 不提供评测 | Serverless 标准版 0 元起、无实例费；企业版实例费 0.245 元/小时；专享 aigw.small.x1 约 3,997.5 元/月；请求、数据处理、公网流量另计 | [6][7][8] |
| 阿里云 PAI | 以计算资源/运行时为主（DLC/EAS/DSW），按实例/节点/分钟计费；不是 token 账单 | 本次未核实 PAI 内建评测细节 | 按量/包年包月/资源包；EAS 实例运行即计费，失败/空闲也可能计费 | [86] |
| 火山方舟 | 用量 API 支持时间/接入点/模型/API Key 过滤；分账支持项目、标签、配置名称/计费单元；账单为财务口径；AgentSentry 可按模型服务/API Key/用户设预算（仅网关流量） | 模型评测：在线/批量推理、JSONL 评测集、Include/Match/BuiltIn/InferenceOnly；AgentKit 评测 Preview | 按 token/资源/接入点；支持智能模型路由（按实际路由模型计费） | [10][11][12][13][14][15] |
| 火山引擎 AI 网关（APIG）/AI 加速网关 | 统一模型入口、多模型路由/主备/权重/性能择优、语义缓存、工具精选、调用观测；本次未核实按 token/用户的账单分摊 | 不提供评测 | 网关实例/流量计费（具体价格未核实）；可接方舟、第三方与自建模型 | [16][89] |
| 百度千帆 | 用量按 API Key/应用 AppID 区分调用量；成本拆分自 2026-04-01 起按“自定义接入点”拆分，按月汇总、延迟约 2 天；usage 含 cached/reasoning/search/plugin token | 模型评估（自动/人工/GSB）；“效果评测任务”可对应用/组件跑批并用裁判模型多维度评分 | 按 token/资源/批量推理；企业级成本拆分需用接入点；部分能力需企业认证 | [17][18][19][20][21] |
| 腾讯云 CMR（模型路由） | 按实例、API Key、用户组、BYOK、标签拆分 Token 与费用；预算/配额超限告警或阻断；全链路审计可写 CLS | 不提供评测 | 实例费 0.3–640 元/小时；按量处理费 0.49 元/百万 token（需先买资源包）；TCU 0.001 元/TCU；CLS 单独计费 | [22][23][24][25] |
| 腾讯云 ADP（原大模型知识引擎/智能体开发平台） | PU/Credit 统一结算；资源看板按空间看模型、工具、任务时长；无终端用户级原生拆分 | 应用评测（消耗 PU）；智能工作台按任务运行分钟计费 | 1 PU=0.001 元；智能工作台 25 PU/分钟；套餐+增购包预付费，不支持后付费；入门/团队/企业版 | [27][28][29] |
| 腾讯云 TI-ONE | 以 CVM 算力+TI 软件订阅计费，按秒/小时；算力/资源报表；不按 token | 产品页称多维模型评测（本次未细核） | 按秒/包年包月/潮汐；需算力管理，非 token FinOps 工具 | [85] |
| 腾讯云 CLS / AI 网关可观测 | AI 网关按实例/模型看请求、Token、TTFT、错误；CLS 存审计日志；未核实按终端用户的账单分摊 | 不提供评测 | CLS 按写流量/存储/索引等计费（标准存储约 0.0115 元/GB/日）；AI 网关实例计费 | [26][30] |
| 华为云 ModelArts / MaaS | MaaS 预置服务按 token；专属部署按计算/存储/日志；调用数据和监控按服务/API Key；未见终端用户级账单 | 模型评测：规则（F1/准确率/BLEU/ROUGE）与大模型评分；支持外部服务评测，最多 10 模型 | token/套餐包；专属资源另计；企业级平台 | [31][32][33] |
| 智谱 | API Key/套餐用量；Coding Plan 团队版可按成员与周期看用量，支持成员消耗上限；费用明细含不同价格类型 token/工具调用 | 本次未见公开的独立模型评测产品 | 按 token/套餐；企业认证、集中账单/专票；缓存存储限时免费（见 deep-05） | [34][35] |
| 月之暗面 Kimi | 组织/项目/API Key；项目预算+TPM 限速；按 Key 消费分析可区分成员；Admin API 可拉日账单/产品账单/请求明细 | 本次未见公开评测产品 | 按 token（K3 缓存写入按 5m/1h TTL）；Admin API 需企业认证且免费；项目预算生效有延迟 | [36][37][38][39] |
| MiniMax | 工作空间；Admin API `/v1/admin/billing/costs` 支持时间桶与 group_by，T+1，可拆到 API Key/费用项；团队空间可管 API Key | 本次未见公开评测产品 | 按量+Token Plan；Admin API 为定向 Beta，需联系销售；1000 积分=7 元 | [40][41][42] |
| 阶跃星辰 StepFun | 组织/项目/成员；项目月度 Credit 上限、成员在项目内上限；授权额度和消费流水可查 | 本次未见公开评测产品 | 企业认证（对公小额打款）；预付费/后付费；1 元=1,000,000 Credit；发票可按购买或消耗金额开 | [43][44][45][46] |
| 讯飞星辰 MaaS | Token Plan 以成员为单位；Token 量包绑定模型+API Key；积分公式分输入/缓存/输出/思考 | 本次未见公开评测产品 | 成员套餐标准 200 元/月（2 万积分）、高级 600、尊享 2000（限时折扣已过期）；错峰 0.8 倍 | [47][48] |
| 商汤大装置 | Token Plan 按人订阅，用量计量到人与应用；API 按 token 后付费，小时级出账 | 本次未见公开评测产品 | 按 token/套餐；企业账户可线上或线下合同；5 小时/周/月额度 | [49][50] |
| 中国移动 MoMA / 中国电信星辰 TokenHub | MoMA 统一 API 网关、Token 生命周期、流式实时计量；团队套餐 50 亿 token/月、50 个 API Key 分配与明细；电信按 token 统一计量 | 未见公开的 agent 任务评测 | 统一入口按 token；可用政企账号；地方创新券可抵扣 token 费 | [51][52][53][54] |

### 2.2 开源/可自托管工具

| 平台 | 成本/用量归因 | 评测 | 计费/部署 | 来源 |
| --- | --- | --- | --- | --- |
| Langfuse | Trace/Session/User/Observation 级；记录 token、成本、延迟；可自定义模型价格；支持多项目 | 支持数据集、评估器、LLM-as-judge、人工标注 | OSS 核心 MIT、可自托管、无使用量限制；企业版加 RBAC/审计/自定义保留；Cloud 在美/欧/日，无中国区 | [66][67][68] |
| FastGPT | 商业版按成员/部门（含下级）/群组、来源筛选；逐笔记录模型输入/输出 token 与单价；XLSX 导出；缓存计费可配 | 有“应用评测”来源/商业版评测列表（本次未细核） | 社区版免费；多租户计费/套餐/资源包属于商业版；多租户 SaaS 需商业授权 | [77][78][79][80] |
| Dify | 企业版仪表盘：消息量、Token Usage/成本；可用 Langfuse/LangSmith 深度观测；Cloud 用 AI Credits | 依赖外部 Langfuse/LangSmith 等；本次未核实其内置评测完整度 | 企业版商业许可；社区版是修改版 Apache 2.0，多租户 SaaS 需商业授权；Cloud 用量计量 | [74][75][76] |
| New API | 用户/令牌级；日志记录请求、模型、输入/输出/缓存 token、费用、耗时；令牌可设额度、模型范围、IP 白名单；支持按量/按次/缓存 token | 无 | 自托管；AGPLv3；适合小团队/运营后台；需自建数据库/Redis | [81] |
| One API/分支 | 用户/令牌/分组；日志含 prompt/completion/cached token、quota、渠道、请求 ID；支持订阅计费来源 | 无 | 自托管；分支众多，许可证与功能需逐个核对 | [82] |
| Higress | 路由/服务/模型级 token 观测；消费者 token 限流；AI 缓存；全链路追踪/指标；可按 consumer 配额 | 无 | Apache 2.0，开源；阿里云 AI 网关为其企业版形态 | [69][70] |
| Apache APISIX | Consumer 级 token 限流与 AI 代理日志（模型、输入/输出 token、TTFT）；**官方明确：token 限制是准入控制，不是计费账本；定价、预算、对账和分摊仍需外部系统** | 无 | Apache 2.0，开源；需配 Redis/日志管道 | [71][72] |
| Kong AI Gateway | Token 感知限流、语义提示词防护、AI 可观测；Konnect Analytics 可看 LLM token 消耗与成本；Metering & Billing | 无 | 开源网关 + 商业 Konnect；Konnect 的企业级成本/分析能力偏 B 端 | [73] |

### 2.3 运营商、工作手机与企业采购

| 平台/形态 | 成本/用量归因 | 评测 | 计费/部署 | 来源 |
| --- | --- | --- | --- | --- |
| 中国移动 MoMA | 统一网关、Token 生命周期、流式实时计量、风险管控与经营分析；团队套餐按 API Key 明细 | 未见任务评测 | 按 token/套餐；政企与互联网账号；团队套餐 50 API Key | [51][52] |
| 中国电信 星辰 TokenHub | 汇聚主流模型，统一接口、统一 Token 计量计费；平台按“用多少 token 付多少费” | 未见任务评测 | 地方创新券可抵扣平台算力/Token 消费 | [53] |
| 中国联通 元景 MaaS | 已通过信通院“可信 AI-Token 运营管理能力”评估；资源纳管、计费账户、运营分析、合规审计 | 未见任务评测 | 企业级 MaaS/运营平台 | [54] |
| 企业级工作手机（Wowoker 等） | 按企业规模/调用量分档；强调设备资产归属、号码脱敏、沟通记录加密留存、远程锁定 | 未见任务评测 | B 端硬件+SaaS+数据+AI；需企业采购/合同 | [55] |

## 3. 与 sujinn 的组合方案

### 3.1 推荐架构

```text
Android App（原生）
  ├─ Keystore：模型商 API Key / 用户登录态
  ├─ 模型代理：按任务签发短期令牌；只暴露 127.0.0.1；预算/限额/路由
  └─ 本地成本账本（SQLite/JSONL）：request、token、重试、验收
            │
            ▼
guest 运行时（DSH/sujinnd）：只连本机代理，不持有厂商 Key
            │
            ▼
月度/日度对账：本地账本 ↔ 厂商用量 API ↔ 厂商账单/发票
            │
            ▼
境内自托管评测/BI：Langfuse（开发/评测）或轻量 SQLite/Parquet 看板
```

- **本地代理是成本归因的第一现场**：请求发出时就写入 task_id、user_id/设备哈希、模型、价格版本、输入/输出/缓存/推理 token、重试次数、验收结果；这比月底从厂商账单“猜归属”可靠，也符合腾讯云实践文章强调的“归属信息必须在消费发生之前就位”。（中）[83]
- **不要给每个终端用户开厂商 API Key**：厂商 Key 只按“环境/应用/企业”开；终端用户用本地代理签发的令牌。这样既避免 Key 配额和管理爆炸，也避免把厂商账单当成 C 端用户账单。
- **代理同时是密钥边界**：与 deep-07 的“原生 App 持有密钥、guest 只见本机端点”一致；成本日志与密钥隔离共用同一入口。

### 3.2 建议的账本字段

`task_id`、`user_id_hash`、`device_id_hash`、`provider`、`model`、`price_version`、`prompt_tokens`、`cache_read_tokens`、`cache_write_tokens`、`output_tokens`、`reasoning_tokens`、`tool_tokens`、`retries`、`latency_ms`、`status`、`acceptance`、`cost`、`currency`、`bill_period`、`provider_request_id`、`gateway_bytes`。

- 字段名可对齐 OTel GenAI：`gen_ai.usage.input_tokens`（含缓存命中）、`gen_ai.usage.cache_read.input_tokens`、`gen_ai.usage.cache_write.input_tokens`、`gen_ai.usage.output_tokens`、`gen_ai.usage.reasoning.output_tokens`；便于以后接入 ARMS/CMR/自建看板。（强）[62]
- **成本公式**：
  ```text
  任务成本 = Σ_attempts(未命中输入×P_in + 缓存读×P_cache_read + 缓存写×P_cache_write
            + 输出×P_out + 推理/工具 token×对应价 + 外部工具费)
            + 网关/流量 + 观测写入 + 评测/裁判 + 存储 + 失败重试
  ¥/成功任务 = 期间全部成本（含失败/评测/观测）/ 验收通过任务数
  ```
- **失败、重试、人工接管、评测都进成本**；不要只统计成功样本。平台没有“验收通过”概念，必须由 sujinn 自己记录。

### 3.3 三方对账

1. **L1 本地账本（近实时）**：每次请求一行；记录 request_id、token、状态、重试。
2. **L2 厂商用量 API（分钟/小时级）**：阿里百炼账单/费用 API、火山方舟 `GetInferenceUsage`、Kimi Admin API、MiniMax Admin API、百度用量接口；作为“用量是否接近”的核对层。
3. **L3 厂商账单/发票（T+1/月级）**：财务口径；确认折扣、免费额度、代金券、调账、税、资源包抵扣。

**差异来源清单**：失败/取消请求是否计费、error 调用是否进控制台用量、缓存写/读/存储、推理 token、工具/搜索 token、网关处理费、长连接折算、时区（UTC+8 vs UTC）、价格版本、免费额度、优惠券、资源包抵扣、发票按充值还是按消耗。逐项记录，月度闭环；不要用一次差异直接推断“平台多收费”。

### 3.4 模型/厂商选择

- **主选**：阿里云百炼或火山方舟——可用量/账单 API、预算、按项目/Key 归因；火山方舟还有智能模型路由与 AgentSentry；阿里有 ARMS/AI 网关/模型评测。**（强）**
- **辅选**：Kimi（组织/项目预算、Admin API、缓存 TTL）或智谱（团队套餐按成员、缓存定价）；如果目标是消费级低价，优先验证 DeepSeek/GLM/豆包 Flash 类档位（见 deep-05）。
- **谨慎**：MiniMax Admin API 定向 Beta、需联系销售；Kimi Admin API 需企业认证；百度成本拆分改为接入点且按月延迟；这些不影响模型能力，但影响自动化对账和 C 端成本核算。**（强）**
- **不要为了“有账单”选 PAI/TI-ONE/ModelArts 专属算力**：它们是计算资源计费（实例运行即计费），不是 token 归因；消费级产品用 API 更简单。**（强）**

### 3.5 评测

- **平台评测只做模型/应用选型**：阿里百炼（裁判/规则/人工）、火山方舟（模型评测/AgentKit Preview）、百度千帆（应用/组件效果评测）、腾讯 ADP（应用评测）、华为 ModelArts（规则/大模型评测）。它们能比较模型或应用版本，但不等于“任务可验收”。**（强）**
- **sujinn 的任务评测仍按 deep-00：40+8 任务、固定预算、四臂对照、任务级验收、¥/成功任务。** 平台评测可作为前置筛选，不能替代自己的验收清单与失败样本。
- **评测成本要单列**：被评测模型推理、裁判模型 token、评测集存储（TOS/OBS/BOS）、人工标注、重复运行。阿里百炼明确“模型评测不额外收服务费，但收被评测模型推理费与裁判模型评分费”；裁判当前限时免费，不应作为长期假设。**（强）** [9]
- 评测数据与生产成本日志分开存放；评测集可能含用户文件，需脱敏、加密、限定保留期。

### 3.6 B 端/工作手机

- 企业账号下按“组织—项目—成员”建 Key，拿到成员/项目用量；用企业的合同、发票、月结/后付费；审计日志按至少 6 个月（如属网络/审计日志）保留。**（强）**
- 运营商 MoMA/TokenHub 可作为统一采购入口，但**运营商是转售/聚合层**，任务级、用户级数据仍需 sujinn 本地代理补齐；采购前确认数据流、日志留存、是否可导出逐请求明细。**（中）**
- 工作手机的采购关注点：设备资产归属、员工离职远程锁定、沟通记录加密留存、按调用量分档、数据不出境、审计与对公结算。**（中）** [55]
- 地方算力/创新券可抵扣 token 消费（如丽水案例），但资格、期限、能否用于 API 调用需逐地确认。**（中）** [53]

### 3.7 不建议的做法

- 直接在 guest 里放厂商 Key 或为每个终端用户开厂商 Key（密钥风险 + 归因/配额不可控）。
- 用 Dify/FastGPT 社区版做多租户 C 端产品而不处理附加许可；两者的多租户 SaaS 均需商业授权。**（强）** [76][79][80]
- 跨用户共享语义缓存：可能返回他人的内容或过时回答；至少按租户/用户/模型/提示词版本隔离，个人数据不进入共享缓存。**（中）**
- 把 prompt/用户 ID 发到境外可观测 SaaS 做成本统计；应自托管或只用元数据。**（强）**
- 把厂商“预算”当硬上限：预算范围可能排除三方模型/训练/PTU；生效有延迟；网关外流量不计入。**（强）**

## 4. 成本/合规注意

### 4.1 容易漏掉的成本

- **网关层**：阿里 AI 网关 Serverless 请求费 0.008–0.015 元/万次，数据处理 0.037 元/GB/小时，公网流量 0.8 元/GB（出入都计），长连接每 30 秒折算 1 次请求；企业版实例 0.245 元/小时；专享实例约 3,997.5 元/月起。**（强）** [7][8]
- **模型路由层**：腾讯 CMR 实例费 0.3–640 元/小时；按量处理费 0.49 元/百万 token（需资源包）；TCU 0.001 元/TCU（1 TCU≈100 万 token）；处理费对缓存/推理/工具 token 也计。**（强）** [23][24][25]
- **可观测层**：ARMS 应用监控约 0.4 元/GB 写入（中国内地），每月指标/链路各 25GB 免费；AI Agent 可观测另有 LLM Span/GenAI Trace 智能分析费（单价本次未核实）；CLS 标准存储约 0.0115 元/GB/日。**（强/中）** [4][5][30]
- **评测层**：被评测模型推理 + 裁判模型 token + 人工 + 数据存储；不要只算“评测任务数”。
- **业务层**：搜索/网页抓取、OCR/文档解析、ASR/TTS、图片/视频生成、MCP 工具、重试、人工接管；这些在平台账单里往往单独计费。**（强）** [9]
- **渠道/财税**：应用商店 30% 抽成、支付通道、税、退款、客服；发票按充值或按消耗开会影响确认收入的时点。**（中）**

中国信通院引用的《中国 FinOps 现状调查报告（2023）》称，超半数企业 IT 资源存在利用不充分/浪费，超过八成企业有成本精细化管理需求；其 SOMM-FinOps 能力包括预算额度、成本感知、成本优化、成本分摊与归集。对 sujinn 的含义是：**先把归因和预算做在消费之前，再谈模型路由/缓存优化；不要等月底从账单猜归属。**（中）[88][90]

### 4.2 账单透明度问题（采购/财务要问）

1. **归因到哪一层？** 多数是 API Key/项目/空间，不是终端用户；Baidu 的 AppID 成本拆分已下线，阿里预算不含三方模型/训练/PTU。**（强）**
2. **预算是否硬上限、范围是什么？** 阿里百炼预算可按账号/空间/Key，但只含阿里直供按量；腾讯 ADP 预付费套餐不支持后付费；火山 AgentSentry 只统计经过网关的调用。**（强）**
3. **生效延迟？** Kimi 项目预算/限额“统计与限制生效存在延迟，延迟期间费用仍需支付”；百度成本拆分延迟约 2 天且按月；MiniMax 费用 T+1；阿里推理账单分钟级但批量/训练为小时级。**（强）**
4. **用量与账单是否一致？** 火山方舟 `GetInferenceUsage` 含 normal/error，控制台调用次数不统计 error；账单是财务口径，需单独核对。**（强）** [11]
5. **优惠/资源包/免费额度怎么抵扣？** 先免费额度、再资源包、再余额等规则会导致“用量”与“实付”不一致；对账要保留抵扣明细。**（强）**
6. **发票按充值还是按消耗？** Kimi 支持按消耗金额或充值金额开票；StepFun 也支持两种口径；企业认证主体才可开企业抬头/专票。**（强）** [38][39][46]

### 4.3 缓存计费

- **分开记 cache read / cache write / cache storage**：Kimi K3 缓存写入按 5m/1h TTL 计费；智谱、讯飞等套餐明确区分缓存命中/输入/输出；DeepSeek 缓存命中折扣极大（见 deep-05 的价格表）。**（强）**
- **缓存是前缀匹配，不是语义相似**；供应商的“上下文缓存”与网关的“语义缓存”是两种东西，后者有质量和隔离风险。**（强）**
- **网关处理费可能对缓存 token 再收一次**（腾讯 CMR 明确包含）；因此“模型缓存省的钱”不等于“总成本同比例下降”。
- **缓存命中率是任务级指标**：每次模型/提示词/工具变更后回归；缓存写入/存储成本要计入；不要让记忆注入破坏稳定前缀（deep-05）。

### 4.4 计量与审计标准

- **AIIA/T 0310-2026**（中国信通院，2026-08-21）从计量管理、计费管理、用量管理、账单管理、账户管理、交易审计六个方向规范 Token 计量计费；**AIIA/T 0308-2026**（2026-08-12）从资源纳管、服务管理、费用管理、运营分析、合规审计规范 Token 运营管理平台。**（中强）** [56][57]
- **国标在编**：《智能计算 词元服务 第2部分：计数规则》（2026-11-30 立项，周期 15 个月）拟规范计数框架、计数方法、结果输出接口，用于供应商计量、用户核验、监管核算；**目前不是已生效强制标准**。**（中）** [58]
- **信通院可信 AI-Token 运营管理能力评估**已开始落地（联通元景 2026-09 通过），可作为 B 端招标的参考资质；但评估细节/费用未核实。**（中）** [54]
- **FOCUS 1.5**（2026-12-03 批准，2026-12-10 公布）新增 AI Model Billing、Requester Attribution，定义模型/token 类型/缓存/输入输出等列；中国平台是否输出 FOCUS 格式未核实。**（中）** [60]
- **OTel GenAI 语义约定**：`gen_ai.usage.input_tokens`（含缓存）、`cache_read`/`cache_write`、`reasoning`，可作为跨平台统一日志字段；指标本身不包含成本，成本需由价格表计算。**（中）** [61][62]

### 4.5 日志、审计与数据出境

- **网络日志**：修订后的《网络安全法》自 2026-01-01 施行，第二十三条要求采取监测、记录网络运行状态和网络安全事件的技术措施，并按规定留存相关网络日志不少于六个月。**（强）** [63]
- **AI 生成内容标识**：用户申请不含显式标识的生成内容时，服务提供者可在协议明确义务后提供，但应依法留存提供对象信息等相关日志不少于六个月（2025-09-01 施行）。**（强）** [64]
- **数据出境门槛**：非敏感个人信息累计 <10 万人可免于安全评估/标准合同/认证；10–100 万人需标准合同或认证；≥100 万人非敏感，或 ≥1 万人敏感，需安全评估；敏感个人信息不足 1 万人也需标准合同/认证（不含重要数据）。（强）[65]
- **对成本统计的含义**：账单/用量日志里若含用户 ID、设备 ID、手机号、prompt，仍可能构成个人信息甚至敏感信息；送境外 Langfuse Cloud（美/欧/日/HIPAA，无中国区）会触发上述判断。**（强）** [66][67]
- **建议**：生产成本账本只存元数据（哈希 ID、模型、token、时间、状态）；prompt/文件内容单独加密存储，按评测/审计目的设保留期；境内自托管；访问最小化；删除/导出遵循 PIPL 与公司流程。**（中）**

### 4.6 发票/对公/采购

- Kimi：支持按消耗或充值开票；企业认证需对公账户打款验证，开票主体为北京月之暗面科技有限公司，技术服务费、税率 6%；企业充值可银行对公汇款（1–5 个工作日到账）。**（强）** [38][39]
- StepFun：企业认证需填写公司信息和对公账户并接收随机打款；发票可按购买或消耗金额开；Credit 在合同到期后 180 天失效；项目/成员上限默认不设置。**（强）** [43][46]
- 腾讯 ADP：套餐+增购包预付费，不支持后付费；企业可按套餐购买；1 PU=0.001 元。**（强）** [28][29]
- 讯飞：Token Plan 按成员订阅；Token 量包绑定模型和 API Key，不可跨模型/转让；到期未用清零。**（强）** [47][48]
- 工作手机/设备采购：手机作为集体福利 vs 业务使用，增值税进项抵扣处理不同（中国税务报刊文）；采购前让财务确认设备、通信费、SaaS 费的税务处理。**（中）** [87]
- 个人开发者：多数平台可个人实名并按个人抬头开票；要企业专票/月结/合同，通常需企业认证或销售联系。**（强）** [38][43]

### 4.7 只有大厂/B 端可用，还是小团队也能用

- **有合同/认证门槛、小团队直接办不了的**：Kimi Admin API（企业认证后）、MiniMax Admin API（定向 Beta）、月结/对公合同/增值税专票、按成员/项目的组织级拆账（StepFun、讯飞、商汤、智谱团队版、MoMA 团队套餐）、工作手机采购、信通院 Token 运营能力评估。**（强）**
- **小团队可用的**：各大模型按 token 后付费 API 与基础用量/账单页；阿里 AI 网关 Serverless 标准版（0 元起步）、ARMS 每月 25GB 免费额度、Langfuse OSS（MIT、自托管免费）、New API/One API、Higress/APISIX（Apache 2.0）。**（强）**
- **能用、但成本/运维对小团队不划算的**：腾讯 CMR（最低 0.3 元/小时 + 资源包）、阿里 AI 网关企业版/专享实例、ARMS/CLS 的长周期审计留存、腾讯 ADP 套餐/应用评测、FastGPT 按成员/部门用量与 Dify 企业仪表盘（商业版）、Langfuse 企业版的 RBAC/审计/自定义保留。**（强）**
- **结论**：小团队能“用起来”，但通常要自己补任务/用户归因、对账、审计和留存；这些正是 sujinn 本地代理 + 账本要解决的。**（中）**

## 5. 未验证/风险

1. **价格与产品状态**：全部为 2026-12-28 访问时点；阿里/火山/腾讯/百度/华为的计费页更新频繁，采购前逐项复核；本报告不含任何 sujinn 真实账单。
2. **百度文档口径冲突**：`多应用管理`（更新 2026-10-09）仍写 AppID 可区分调用量与账单费用，`成本拆分`（更新 2026-11-11）写 2026-04-01 起 AppID 成本拆分下线、改为接入点。以“成本拆分”页为准，AppID 仍可用于调用量；采购前向百度确认。**（强）**
3. **华为/腾讯的终端用户归因**：华为 ModelArts 未见终端用户级账单；腾讯 CMR 有用户组/API Key，但是否能直接到“终端用户”取决于如何建组/Key；本次未做控制台实测。
4. **阿里 AI Agent 可观测的智能分析单价**：官方页写“按实际分析的 LLM Span 和 GenAI Trace 数量收费”，本次检索未取得单价，需在费用中心/价格页确认。**（中）**
5. **腾讯 ADP“应用评测”的完整功能与计费**：仅从 PU 抵扣场景确认存在“应用评测”，本次未逐页核实其数据集/裁判/报告能力。
6. **Kimi Admin API、MiniMax Admin API 的可用性**：Kimi 需企业认证；MiniMax 为定向 Beta、需联系销售；个人/小团队当前可能不可用，政策会变化。
7. **CAICT 标准的性质**：AIIA/T 是行业技术规范，非强制法规；国标“计数规则”仍在制定（15 个月周期）；不能据此声称“平台已合规”。**（中）**
8. **FOCUS 1.5 在中国平台的实际采用**：本次未找到阿里/火山/腾讯等输出 FOCUS 的官方说明；只能作为设计参考。
9. **网关/观测的计量差异**：不同网关对长连接、流式、失败请求、缓存 token、工具 token 的计数不完全一致；需用 1 周真实流量做对账实验。
10. **语义缓存隔离**：多用户共享语义缓存可能泄露隐私、返回过期答案；本次未找到国内平台对跨租户语义缓存隔离的明确 SLA。
11. **数据出境分类**：阈值是“个人信息”数量；prompt 中可能含敏感个人信息或重要数据；具体分类与豁免需法务/网信确认，不能仅按 token 日志“看起来匿名”。
12. **Dify/FastGPT 许可证**：多租户 SaaS 需商业授权；本报告不构成法律意见；若 sujinn 只把其用于内部评测/单租户 B 端，边界不同。
13. **“六个月”适用范围**：网络安全法的“网络日志”与 AI 标识的“日志”不是所有成本数据的统一保留期；财务凭证/发票另有财税要求，需财务/法务确认。
14. **未做集成测试**：未验证阿里/火山/Kimi/MiniMax 的账单 API 与本地字段的映射，也未验证移动端代理的时延、耗电与长连接计费。

## 6. 来源清单

**阿里云**
1. [百炼：账单查询与成本管理](https://help.aliyun.com/zh/model-studio/bill-query-and-cost-management)（更新 2026-12-22）
2. [百炼：模型用量](https://help.aliyun.cn/zh/model-studio/model-usage-statistics)（更新 2026-12-07）
3. [百炼：预算管理](https://help.aliyun.com/zh/model-studio/budget-management)（更新 2026-11-27）
4. [ARMS：LLM 场景化分析/会话分析](https://help.aliyun.com/zh/arms/application-monitoring/user-guide/llm-scenario-based-analysis)（更新 2026-06-02）
5. [云监控 2.0：AI Agent 可观测计费](https://help.aliyun.com/zh/cms/cloudmonitor-2-0/ai-agent-observability-billing)（更新 2026-12-10）
6. [AI 网关产品页](https://www.aliyun.com/product/aigw)（更新 2026-10-29）
7. [AI 网关 Serverless 新版本计费](https://help.aliyun.com/zh/api-gateway/ai-gateway/product-overview/overview-of-billing-during-the-serverless-public-preview-of-the)（更新 2026-12-10）
8. [AI 网关专享实例计费](https://help.aliyun.com/zh/api-gateway/ai-gateway/product-overview/free-product-templates)（更新 2026-12-04）
9. [百炼：模型评测](https://help.aliyun.com/zh/model-studio/model-evaluation-overview)（更新 2026-11-19）；[大模型评估维度](https://help.aliyun.com/zh/model-studio/evaluation-dimension-llm)（更新 2026-11-03）
86. [PAI 计费指南](https://www.alibabacloud.com/help/en/pai/product-overview/pai-product-purchase-guidelines)（更新 2026-10-09）

**火山引擎**
10. [方舟：分账最佳实践](https://docs.volcengine.com/docs/ark/practice-guidance-for-modelark-bill-split)（更新 2026-12-21）
11. [方舟：GetInferenceUsage](https://docs.volcengine.com/docs/ark/get-inference-usage-api)（更新 2026-12-15）
12. [方舟：智能模型路由](https://docs.volcengine.com/docs/ark/intelligent-model-routing)（更新 2026-12-24）
13. [AgentSentry：模型预算规则](https://docs.volcengine.com/docs/agent-sentry/configure-model-budget-rules)（更新 2026-12-01）
14. [方舟：创建模型评测任务](https://docs.volcengine.com/docs/ark/create-model-evaluation-tasks)（更新 2026-12-24）
15. [AgentKit：评测闭环](https://docs.veadk.xyz/productions/agentkit-cli/archives/0.52.0/zh/workflows/evaluation)（2026-09-19）
16. [火山引擎 AI 加速网关：产品优势](https://docs.volcengine.com/docs/station-wide-acceleration/ai-accelerated-gateway-benefits)（更新 2026-08-06）
89. [火山引擎 API 网关：What is an AI gateway?](https://www.volcengine.com/docs/6569/1356167?lang=en)（更新 2026-06-30）

**百度**
17. [千帆：多应用管理](https://cloud.baidu.com/doc/qianfan-docs/s/4m8r4x5ej)（更新 2026-10-09）
18. [千帆：成本拆分使用说明](https://cloud.baidu.cn/doc/qianfan/s/5mnelz9im)（更新 2026-11-11）
19. [千帆：用量统计说明](https://intl.cloud.baidu.com/zh/doc/qianfan/s/km96ryv9w-intl)（更新 2026-03-25）
20. [千帆：批量任务管理/效果评测](https://cloud.baidu.cn/doc/qianfan/s/omh4sts99)（更新 2026-11-11）
21. [千帆：创建自动评估任务](https://cloud.baidu.cn/doc/qianfan/s/gmh4sucbh)（更新 2026-11-10）

**腾讯云**
22. [模型路由 CMR：产品概述](https://cloud.tencent.com/document/product/1829/134047)（更新 2026-12-11）
23. [CMR：实例费](https://cloud.tencent.com/document/product/1829/137430)（更新 2026-09-15）
24. [CMR：处理费](https://cloud.tencent.cn/document/product/1829/137429)（更新 2026-09-15）
25. [CMR：TCU 费](https://cloud.tencent.com/document/product/1829/137431)（更新 2026-09-15）
26. [AI 网关：请求监控](https://cloud.tencent.com.cn/document/product/1826/134845)（更新 2026-11-17）
27. [ADP：PU 资源使用场景](https://cloud.tencent.com/document/product/1759/127343)（更新 2026-12-08）
28. [ADP：计费概述（套餐订阅）](https://www.tencentcloud.com/zh/document/product/1254/77441)（更新 2026-11-16）
29. [ADP：智能工作台计费](https://cloud.tencent.com.cn/document/product/1759/130637)（更新 2026-06-22）
30. [CLS：产品定价](https://cloud.tencent.com/document/product/614/45803)（更新 2026-07-16）
85. [TI-ONE 产品页](https://cloud.tencent.com/product/tione)（2026-12 访问）

**华为云**
31. [ModelArts：推理部署（新版）计费项](https://support.huaweicloud.com/intl/zh-cn/price-modelarts/inference2.0-modelarts-0074.html)（更新 2026-12-11）
32. [ModelArts：创建模型评测任务](https://support.huaweicloud.com/model-evaluation-modelarts/model-evaluation-modelarts-0005.html)（更新 2026-07-15）
33. [ModelArts Studio（MaaS）用户指南](https://support.huaweicloud.com/intl/zh-cn/usermanual-maas-modelarts/MaaS用户指南-pdf.pdf)（2025-11-20）

**模型平台**
34. [智谱：GLM Coding Plan 团队版权益](https://docs.bigmodel.cn/cn/coding-plan/team)（更新 2026-11-24）
35. [智谱：API 定价](https://docs.bigmodel.cn/cn/guide/start/pricing)（2026-12 访问）
36. [Kimi：Admin API](https://platform.kimi.com/docs/guide/org-admin-api)（更新 2026-12-25）
37. [Kimi：组织管理最佳实践](https://platform.kimi.com/docs/guide/org-best-practice)（更新 2026-12-18）
38. [Kimi：账号与财务](https://platform.kimi.com/docs/guide/account-and-payments)（更新 2026-12-14）
39. [Kimi：充值与开票](https://www.kimi.com/help/kimi-api/api-billing-and-finance)（更新 2026-12-18）
40. [MiniMax：Admin API 概览](https://platform.minimaxi.com/docs/api-reference/admin/overview)（更新 2026-12-18）
41. [MiniMax：查询按量付费费用](https://platform.minimaxi.com/docs/api-reference/admin/billing/costs)（更新 2026-12-18）
42. [MiniMax：Token Plan FAQ](https://platform.minimax.cn/docs/m-plan/faq)（更新 2026-12-13）
43. [StepFun：计费与额度](https://platform.stepfun.com/docs/zh/guides/organization/credits.md)（2026-12 访问）
44. [StepFun：项目管理](https://platform.stepfun.com/docs/zh/guides/organization/projects.md)（更新 2026-11-20）
45. [StepFun：项目 API Key](https://platform.stepfun.com/docs/zh/guides/organization/api-keys.md)（2026-12 访问）
46. [StepFun：常见问题](https://platform.stepfun.com/docs/zh/faq/common-questions)（2026-12 访问）
47. [讯飞：Token Plan 企业版](https://maas.xfyun.cn/document/guide/5、套餐订阅/5.2%20Tokenplan.html)（2026-07 访问）
48. [讯飞：Token 量包](https://maas.xfyun.cn/document/guide/5、套餐订阅/5.3%20token量包.html)（2026-12 访问）
49. [商汤：云端 MaaS/Token Plan](https://partner.sensetime.com/cloud-maas?nav=20261029)（2026-10-29）
50. [商汤：Tokens 按量后付费](https://www.sensecore.cn/help/docs/model-as-a-service/nova/pricing)（2026-02-28）

**运营商/工作手机**
51. [中国移动 MoMA 发布](https://finance.sina.cn/2026-05-08/detail-inhxemqf2244868.d.html)（2026-05-08）
52. [中国移动 MoMA Token Plan 团队套餐](http://mp.weixin.qq.com/s?__biz=MzUxNTEwNzEyNQ==&mid=2247624360&idx=1&sn=2e4cec2ad2541227857261c9f8803f95)（2026-05-29）
53. [中国电信：丽水平台上线](https://www.chinatelecom.com.cn/ct/news/gdxw/167976.html)（2026-07-31）
54. [中国联通元景通过信通院 Token 运营评估](http://mp.weixin.qq.com/s?__biz=Mzg3ODU5NDI0MQ==&mid=2247504014&idx=1&sn=665bc5ec6d7b0bc79c089c03909edbb0)（2026-09-30）
55. [深兰 Wowoker 工作手机](https://m.tmtpost.com/8186683.html)（2026-10-29）

**标准/法规/方法论**
56. [中国信通院：Token 计量计费管理能力规范 AIIA/T 0310-2026](http://mp.weixin.qq.com/s?__biz=Mzk0MDUzOTcxNg==&mid=2247502355&idx=1&sn=eabd95f1d9573b7ff6f77f681eccbe6a)（2026-08-21）
57. [中国信通院：Token 运营管理能力规范 AIIA/T 0308-2026](http://mp.weixin.qq.com/s?__biz=Mzk0MDUzOTcxNg==&mid=2247502219&idx=3&sn=b9df9f0e8ef04aaaf27820f65b219325)（2026-08-12）
58. [全国标准信息平台：智能计算 词元服务 第2部分：计数规则（在编）](https://std.samr.gov.cn/gb/search/gbDetailed?id=5C13700CB74F1D58E06397BE0A0AAB64)（2026-11-30）
59. [中国信通院：高质量 Token 服务标准体系](https://aihub.caict.ac.cn/docs/L2kZbGXV9TiR)（2026-07-02）
60. [FinOps Foundation：Introducing FOCUS 1.5](https://www.finops.org/insights/introducing-focus-1-5/)（2026-12-10）
61. [OpenTelemetry：GenAI 语义约定](https://opentelemetry.io/docs/specs/semconv/registry/attributes/gen-ai/)（2026 访问）
62. [OpenTelemetry：GenAI signals/attributes 参考](https://raw.githubusercontent.com/ScaleDockHQ/llm-skills/refs/heads/main/skills/opentelemetry-genai/references/attributes-and-signals.md)（2026-10-11，二手整理）
63. [《中华人民共和国网络安全法》（2025-10-28 修订，2026-01-01 施行）](https://flk.npc.gov.cn/detail?title=%E4%B8%AD%E5%8D%8E%E4%BA%BA%E6%B0%91%E5%85%B1%E5%92%8C%E5%9B%BD%E7%BD%91%E7%BB%9C%E5%AE%89%E5%85%A8%E6%B3%95&id=021e7d7684474107b8f3febbb1c4f8b5)
64. [《人工智能生成合成内容标识办法》](https://www.cac.gov.cn/2025-03/14/c_1743654684782215.htm)（2025-03-14，2025-09-01 施行）
65. [《促进和规范数据跨境流动规定》](https://www.cac.gov.cn/2024-03/22/c_1712776611775634.htm)（2024-03-22）

**开源/自托管**
66. [Langfuse：Self-Hosted Pricing](https://langfuse.com/pricing-self-host.md)（更新 2026-12-23）
67. [Langfuse：Security & Compliance](https://langfuse.com/security.md)（更新 2026-12-23）；[Data regions](https://github.com/langfuse/langfuse-docs/blob/7982ae0d3dd22402584fa114bf991221303affb1/content/security/data-regions.mdx)（2026-12-22）
68. [Langfuse vs. Arize AX/Phoenix](https://langfuse.com/compare/arize-phoenix.md)（2026-12-27）
69. [Higress：Token Management](https://higress.cn/en/docs/ai/scene-guide/token-management)（2025-03-03）
70. [Higress：一键部署 AI 网关](https://higress.ai/docs/ai/quick-start/)（2025-03-24）；[Apache 2.0 与 CNCF](https://higress.ai/en/blog/higress-mmse_awbbpb_ogkag4221zwzcvhb/)（2026-06-26）
71. [Apache APISIX：AI 网关核心功能](https://apisix.apache.org/zh/blog/2025/02/24/apisix-ai-gateway-features/)（2025-02-24）
72. [Apache APISIX：Redis 共享 token 配额](https://apisix.incubator.apache.org/cookbooks/redis-shared-token-quota/)（2026-08-25）
73. [Kong AI Gateway](https://developer.konghq.com/ai-gateway.md)（2026 访问）；[Kong AI 成本管理](https://konghq.com/blog/enterprise/ai-input-vs-output-cost-management)（2026-03-10）
74. [Dify Enterprise：Dashboard](https://enterprise-docs.dify.ai/en/2.5.x/use/monitor/analysis)（更新 2026-08-21）
75. [Dify：Beyond the Token Bill](https://dify.ai/de/blog/beyond-the-token-bill-tracking-real-ai-agent-costs-and-value)（2026-11-12）
76. [Dify Community Edition 许可证（阿里云市场）](https://marketplace.alibabacloud.com/products/56680003/sgcmgj00035798.html)（2025-06-10）
77. [FastGPT：使用记录与账单发票](https://doc.fastgpt.cn/guide/workspace/usage-and-billing)（更新 2026-12-09）
78. [FastGPT V4.18.0 更新说明](https://doc.fastgpt.cn/self-host/upgrading/4-18/4180)（2026-12-04）
79. [FastGPT：开源协议](http://doc.fastgpt.io/zh-CN/docs/introduction/opensource/license)（更新 2026-03-03）
80. [FastGPT 社区版介绍（含社区/商业版对比）](https://doc.fastgpt.cn/guide/version/opensource/intro)（更新 2026-12-09）
81. [New API：开源 AI 网关](https://www.newapi.pro/zh/ai-gateway)（2026-12-23）；[README](https://github.com/QuantumNous/new-api/blob/main/README.zh_CN.md)
82. [One API Pro：日志接口](http://doc.one-api.pro/api/log)（2026 访问）
83. [腾讯云开发者：构建企业级 LLM 网关：计价、路由、治理的五级演进](https://cloud.tencent.com.cn/developer/article/2752975)（2026-09-29，实践文章）
84. [阿里云：AI 网关 8 个场景与实践](https://developer.aliyun.com/article/1659186)（2025-03-29）；[AI Agent Handbook 第 9 章](https://aliyun.github.io/ai-agent-handbook/run/chapter-09/overview.html)（2026-11-07）
87. [中国税务报：手机用途与税务处理](https://anhui.chinatax.gov.cn/art/2024/2/23/art_9510_1153794.html)（2024-02-23）
88. [中国信通院：FinOps 演进与实践（含《FinOps 产业发展研究报告（2025）》）](https://mp.weixin.qq.com/s?__biz=Mzg2NTUyNjkzMQ==&mid=2247553353&idx=2&sn=ef76635834bb1e00ee20f593c5fcd868)（2026-02-13）
90. [中国信通院：SOMM 运维能力成熟度测评体系解读（含 FinOps 精细化运维）](http://mp.weixin.qq.com/s?__biz=Mzg2NTUyNjkzMQ==&mid=2247551058&idx=1&sn=02239171ae08e6468b5b2aaed0d5cd14)（2025-05-28）

> 说明：本报告中的“建议”是研究性建议，未经 sujinn 本地实验验证；所有价格、产品状态与法规均需在上线/采购前按当日官方页复核，不构成法律或税务意见。
