# 观测/评测平台如何统计 LLM/Agent 成本——对 sujinn 的调研

> **调研日期**：2026-12-28（Asia/Shanghai）。**性质**：只读调研，未修改 sujinn 代码、未 git commit。
> **范围**：LangSmith、Langfuse、Braintrust、Helicone、Arize Phoenix、W&B Weave、Opik (Comet)、Promptfoo、DeepEval/ConfidentAI、Ragas、AgentOps、LangWatch、Athina、Keywords AI/Respan、Datadog LLM Observability、New Relic AI Monitoring、TruLens、OpenLLMetry、LiteLLM、Portkey、OpenTelemetry GenAI semantic conventions。
> **前序阅读**：`docs/research/deep-00-synthesis.md`、`deep-02-rigor-and-evaluation.md`（§4.4 固定预算、§4.8 日志字段）、`deep-05-cost-unit-economics.md`（缓存与 ¥/成功任务）。
> **证据强度**：**强**＝官方文档/代码/规格直接说明，且与多来源一致；**中**＝官方页面但不完整、或只有单一来源/第三方核对；**弱**＝未能核实、推断或仅见二手转引。所有价格为 **2026-12-28 访问时点**的公开标价，美元未折算；私有/定制价格标为“未能核实”。

## 0. 结论速览

1. **Token usage 有事实约定，成本（cost）没有统一标准。**（强）OTel GenAI 在 2026-12 仍是 Development；截至 2026-12-10 对 v0.1.0 的核对显示 26 个 GenAI 指标中没有成本指标，`gen_ai.usage.cost.*` 的提案（PR #443，2026-08-09 开出）仍未合并。LangSmith、Langfuse、Braintrust、Datadog 各自用价格表/自定义成本算费用，字段与口径互不相同。**sujinn 必须自己拥有价格表与成本口径。** [1][2][3][4][7][12][18][51]
2. **缓存读/写和推理 token 必须先归一化成“互斥桶”再计价。**（强）OpenAI 的 `prompt_tokens` 包含缓存读、`completion_tokens` 包含 reasoning；OTel 的 `gen_ai.usage.input_tokens` 包含缓存、`output_tokens` 包含 reasoning；Langfuse 则把 `input`/`output` 定义为**不含** `input_*`/`output_*` 的互斥桶。直接照抄供应商字段会重复计费。 [1][2][12][46]
3. **行业的成本归因止于 trace/session/user/tag，不到“任务”与“成功”。**（强）各平台都能给出每次调用、整条 trace、会话、用户、标签维度的成本；但任务的“成功/失败”是分数或人工反馈，不是成本维度。通用“每成功任务成本”必须自己做 join；调研中只发现 LangSmith 在 2026-11 为**编码 Agent**推出 `outcomes`（把线程关联到 PR，按 merged/open/closed 看花费），不是通用任务。 [7][11][12][14][15]
4. **最适合 sujinn 的不是某个平台，而是“手机本地 SQLite 账本 + OTel 兼容命名 + 自算成本”。**（中强）21 个工具没有一个面向手机/单机离线运行：Langfuse/Opik 自托管可行但要 ClickHouse/Postgres/Redis 等，属于开发机服务；Phoenix 虽可单容器 SQLite，但许可证是 Elastic License 2.0 且生产在线评估弱；SaaS 平台与“数据不出手机”冲突。**若要在开发机选一个评测后台，Langfuse（MIT 核心、自托管）最贴近“成本+评估+人工反馈”；它仍不能替代 sujinn 自己的 task/success 定义。** [13][25][35]
5. **现有工具的系统性缺口**：工具/API/检索成本多数只能自定义或没有；**评委（judge）与评估调用**常单列但不会被算进“任务成本”；记忆构建/维护、人工接管分钟数、手机耗电/时延基本无人统计；成本统计默认按“成功的/全部的 trace”而不是“全部任务尝试”；没有固定预算下的多臂对照、方差/置信区间、pass^K；没有人民币、峰谷价、缓存写溢价的统一处理。 [7][12][34][49][56]
6. **sujinn 现状（代码级事实）**：`attempts.tokens` 只存 ACP `UsageUpdate` 的累计**总 token**（按 attempt 取 `MAX`），没有输入/输出/缓存/推理拆分；Lead 的 `Usage` 事件被丢弃；记忆整合走 headless DSH，未记录用量；`budget.task_tokens`/`budget.daily_tokens` 只有 token，没有钱；`docs/design-v1.md:660` 明确说“未按真实费用计费”。这是补齐成本统计时首先要改的地方。 [5]
7. **建议的落点**：新增 `usage.recorded`（调用级、互斥桶、micro 金额、价格快照）与 `task.outcome`（任务级成功/失败/预算耗尽）两个事件，保留现有 events/attempts 结构；用 `sum(全部运行的 product 成本) / 成功任务数` 定义“每成功任务成本”，评估/记忆构建成本单列 scope。字段与迁移见 §4。 [5][12]

## 1. 范围与方法

- **纳入**：上述 21 个工具的成本统计方式（调用/步骤/trace/会话/用户/标签/任务）、token 类型、自定义单价、工具/API 成本、是否支持每成功任务成本、在线/离线评估、人工反馈、导出、许可证、部署和公开价格；另核对了 OTel GenAI semantic conventions。
- **方法**：截至 2026-12-28，完成 30+ 次 web_search/web_fetch；优先官方文档、官方定价页、GitHub 仓库与 GitHub API（许可证）、PR/issue；第三方文章只用于官方页缺失的补充，并单独标注。日期均按来源页面标注或访问日。
- **代码核对**：只读检查了 sujinn 的 `events.rs`、`methods.rs`、`db.rs`、`orchestrator.rs`、`dsh.rs`、`lead.rs`、`settings.rs` 与 `docs/design-v1.md`，未做修改。
- **限制**：未逐个安装/运行平台；部分官方页面内容被截断（如 Opik cost center、LangWatch 定价页）；部分“在线/离线评估”“导出”能力只核到产品页或文档目录，未做端到端验证；下文凡未明确标注者，默认“官方文档可查”，更强的“已实测”均未做。
- **需求对应**：sujinn 的核心问题是“**完成一个任务总共花了多少钱、其中模型/工具/记忆/人工各多少、失败是否计入、与成功率如何并列**”。因此本文把“成本”与“评估”放在同一张账本里看，而不是把两者当成两套系统。

## 2. 工具对照表

> 说明：成本列只写**官方可见的统计能力**；"—"= 未见到原生能力或未能核实。价格只列公开档位，截止 2026-12-28。表内 [n] 对应 §7。

| 工具 | 成本统计与归因 | 评估/人工反馈 | 部署/许可/价格 | 来源 |
| --- | --- | --- | --- | --- |
| **LangSmith** | 自动记录 LLM token/成本；UI 分 Input（含 cache read 等子类）、Output（含 reasoning 等子类）、**Other**（工具调用/检索/自定义 run 成本）；可按 run/trace/thread 汇总，子 run 要带 `session_id`/`thread_id`；支持自定义模型价目表 | 离线数据集/实验、在线评估（LLM-as-judge/代码）、标注队列、人工反馈、线程级评估；编码 Agent 有 PR outcome | 闭源；云 Developer 免费 5k traces，Plus $39/席/月含 10k traces；**自托管/混合仅 Enterprise** | [6][7][8][9][11] |
| **Langfuse** | `usage_details`（输入/输出及任意 usage type）与 `cost_details`（金额可注入）；支持自定义模型定义、按内容长度/模型参数/metadata 分档价；成本可注入或推断；**仅 generation/embedding 观测计成本**；可按 trace/session/user/tags/metadata 汇总；有 Metrics API | 在线 LLM-as-judge/决策模型/代码评估、离线数据集与实验、CI/CD、标注队列、用户反馈、人工 vs AI 评分校准 | 核心 MIT；自托管免费（全核心功能）；云 Hobby 免费 50k units/月，Core $29/月，Pro $199/月；自托管需 ClickHouse 等 | [12][13][14][15] |
| **Braintrust** | 记录 prompt/completion/total、cache read、cache creation、reasoning 等 token；用 `estimated_cost()`/成本分量 SQL；自定义 provider/价格与 span metrics；可按 trace/span/tags/metadata（用户/租户用 metadata/tags 表达） | 离线实验、在线规则/评分器、human review/标注、feedback SDK、SDK 级评估器 | 商业平台；Starter 免费（1GB 处理、10k scores），Pro $249/月，Enterprise 自托管/BYOC；**控制面始终由 Braintrust 运营**；autoevals MIT | [16][17][18][19][20] |
| **Helicone** | 请求级成本；走 AI Gateway 时称“100% 准确”，直连 provider 时为 best-effort；模型注册表含 prompt/completion/cacheRead/cacheWrite 单价；sessions、用户指标、custom properties 可归因；工具成本无原生 | 分数 API、用户反馈、datasets/playground；完整离线实验/在线评估队列未核实 | Apache-2.0；自托管；托管 Hobby 10k 请求、Pro $79/月、Team $799/月；页面公告“Helicone 现属 Experiential Labs” | [21][22][23] |
| **Arize Phoenix** | 按模型价目表自动算 LLM/decision-model/embedding 的 token 成本；可自定义价格；汇总到 trace/session/experiment/project；依赖 OpenInference 属性；工具/人工成本不原生 | 数据集、实验、SDK/服务端 evaluators、人工/用户 annotations；官方定位偏开发调试，**在线生产评估/告警/标注队列弱**（第三方对比亦如此） | **Elastic License 2.0（source-available，非 OSI）**；自托管免费、无功能限制，SQLite/Postgres 单容器；Arize AX 托管 Free 25k spans、Pro $50/月 | [24][25][26][27][28] |
| **W&B Weave** | 对支持的集成自动读 provider usage 并按内置价格估成本；自定义成本用 `add_cost`（按 prompt/completion 每 token，可设生效日期）；trace/call 级；受支持集成外的 token 类型支持未核实 | Weave Evaluations、生产 monitors/signals、远程 scorer、人工 annotations/feedback | SDK Apache-2.0，但**服务端闭源**，自管理部署需 W&B 授权；CoreWeave Forge 计费：Free 1GB，Pro $60/月含 1.5GB，超出 $0.10/MB | [29][30][31][32][33] |
| **Opik (Comet)** | Cost center：按 model/provider/usage 计输入输出、cache read/write（缺失时按 input 价）、audio/image 等；支持自定义单价与**按单位费率**（web search、图片、视频秒、GPU 时间）；trace 成本=各 span 之和 | 数据集/实验、在线评估规则、LLM-as-judge、自定义指标、人工反馈/标注（未逐项核实）；README 明确含在线评估与 experiments | **Apache-2.0，全平台可免费自托管**；有托管云与 Comet 企业版（具体云端额度未核实） | [34][35] |
| **Promptfoo** | 每个测试/provider 的推理成本；`cost` 断言可限制成本；**仅离线 eval**；没有生产 tracing、用户/会话归因 | YAML 测试、断言、模型对比、红队；无生产观测；企业版才提供持续监控 | CLI MIT；Community 免费、Enterprise 定制；2026-03-09 被 OpenAI 收购，官方称保持开源 | [36][37][38] |
| **DeepEval / Confident AI** | Confident AI 支持手动/按模型自动记录 LLM 成本与延迟（trace span 级）；DeepEval 核心是评估框架，**未见内置 token 预算门禁**（TokenBudgetMetric PR 2026-07 仍开放；未核实是否另有实现） | DeepEval 的 pytest 风格指标；Confident AI 提供在线评估/分类、标注队列、模拟对话等 | DeepEval Apache-2.0；Confident AI Starter $200/月、Team $2,000/月；on-prem 在企业版 | [39][40][41] |
| **Ragas** | 不统计成本，只有评估指标；judge LLM 费用由用户自己承担/自行记 | 离线 RAG 指标、合成测试集、实验；无托管看板 | Apache-2.0；免费 Python 库；仓库现属 vibrantlabsai | [42] |
| **AgentOps** | 每次 LLM span 记 prompt/completion token 与估计成本；工具调用可写自定义成本（`gen_ai.usage.total_cost`，**无货币单位**，见 issue）；session/trace/span/tags；成本按 session 聚合 | 以 tracing/成本为主；内置评估/离线实验能力未逐项核实 | Python SDK/app MIT；Basic 免费 5k events，Pro 起 $40/月，Enterprise 含自托管；有自托管文档 | [43][44][45] |
| **LangWatch** | 自动捕获 input/output/cached/reasoning token，按每日更新的 350+ 模型价格表计算；支持 OTel 属性、手动覆盖综合成本；span/trace 级，另有 thread 级评估 | 离线评估、在线生产评估、annotations inbox（人工评论/分数/纠错）、数据集/实验、LLM-as-judge | 主体 Apache-2.0，可自托管；Enterprise 功能单独授权；云定价按 2026-02 官方博客（€29/席/月，200k events 免费、超出 $1/100k；现行以官网为准） | [46][47][48] |
| **Athina** | 记录 inference 成本/延迟，可配自定义模型；在线评估自身成本有采样/成本提示；按 log/session_id 归因；导出 logs | 在线评估（50+ 预设/自定义）、数据集/实验、prompt 版本；人工审核未核实 | 闭源 SaaS；Free 10k logs/月，Pro 定制价，Enterprise 定制 | [49] |
| **Keywords AI → Respan** | 网关记录请求并定价；traces 中 LLM/tool/retrieval/agent turn 各有 cost，按 trace/feature/customer 汇总；SQL 查询 | 在线/离线 evals、LLM-as-judge、datasets、experiments、prompt 管理；人工评估见第三方描述、官方未核实 | 闭源；Free/Team/Enterprise；Free 含 1k scores、5 datasets、2 个 LLM judge，Team 超出 $1/1k scores；2026-02 更名 Respan | [50] |
| **Datadog LLM/Agent Observability** | 支持模型按公开价自动算每条 LLM/embedding 请求成本，也可手填成本；兼容 OpenAI/OTel/OpenInference/OpenLLMetry/Langfuse 的 token 键，含 cache_read/cache_write/reasoning；按 span/trace/tags（会话汇总未逐项核实） | 自动/自定义 evaluators、annotation queues（人工审阅/打标）、datasets、automations；有离线实验能力但未逐项核实 | 闭源 SaaS；Free 40k LLM spans/月，Pro $160/月（年付）含 100k，超出 $3.50/10k；仅计 LLM span，tool/workflow span 不计；15 天保留 | [51][52] |
| **New Relic AI Monitoring** | 以 token 计费/展示（按 model、prompt/completion 拆分）；可用自定义属性查看 feature/customer 的 token 花费；AI 数据按 ingest 计费，未见独立 AI 价格；精确自动“换算成钱”的价格规则未核实 | 生产消息抽样 evaluations（预览）、自定义 judge（预览）；离线实验/数据集能力未核实 | 商业 SaaS；永久免费档含 100GB/月 ingest、1 个完整席位；AI 能力作为平台消费计费 | [53] |
| **TruLens** | 基于 OTel；每 span/record 可展示 token 与 cost；`ai.observability.cost.*` 是 TruLens 自有扩展，非 OTel 官方；可写 conversation_id 做多轮归因 | 离线 feedback functions、RAG Triad 等指标、对话级评估；无托管在线评估/人工队列（未核实） | MIT；免费自托管；Snowflake 维护 | [54] |
| **OpenLLMetry** | 只做 OTel 打点：token usage 属性/span；**不做成本计算、不存数据、不评估**；成本需下游（Langfuse/Datadog 等）算 | 无 | Apache-2.0；免费；Traceloop 云 Free 50k spans/月 | [51][55] |
| **LiteLLM** | 每次调用返回 `response_cost`；按 `model_prices_and_context_window.json` 定价，可覆盖/注册模型价；缓存/推理 token 定价在 2026-09 补齐；spend logs 可按 key/user/team/org，支持预算上限 | 无评估/人工反馈 | 核心 MIT；企业功能另授权；可自托管网关或直接作为 SDK | [56][57] |
| **Portkey** | 网关记录请求与实时成本；请求 metadata 可带 user/session/trace/tenant/feature 做成本归因；预算与 per-user 成本 API；自定义价格细节未核实 | 无评估套件；有 guardrails、日志、prompt 管理 | 网关 MIT；托管方案；第三方称 Production 约 $49/月、含 10 万 logs（官方准确价格未能核实） | [58] |
| **OTel GenAI semconv** | 只定义遥测约定：span 属性 `gen_ai.usage.input_tokens`（含缓存）/`output_tokens`（含 reasoning）、`cache_read/cache_write.input_tokens`、`reasoning.output_tokens`；指标按 token 类型；**成本指标不在 v0.1.0 的 26 个指标内，通用成本约定仍在提案（PR #443）** | 无（不存储、不评估） | Apache-2.0；`Development` 状态，名称可能变 | [1][2][3][4] |

## 3. 成本统计约定与缺口

### 3.1 Token 字段的“事实标准”及其陷阱

| 口径 | 语义 | 结果 |
| --- | --- | --- |
| OpenAI usage | `prompt_tokens` 包含缓存读；`completion_tokens` 包含 reasoning；`prompt_tokens_details.cached_tokens`、`completion_tokens_details.reasoning_tokens` 是细分 | Langfuse 会把缓存读从 `input` 中扣除再存，strict schema 才识别；直接相加会重复计费 |
| Anthropic usage | `input_tokens`、`cache_creation_input_tokens`、`cache_read_input_tokens`、`output_tokens` 并列 | 输入由三个桶相加；缓存写可能比普通输入贵 |
| OTel GenAI 属性 | `gen_ai.usage.input_tokens` **包含**缓存、`output_tokens` **包含** reasoning；另有 `cache_read.input_tokens`、`cache_write.input_tokens`、`reasoning.output_tokens` | 适合作为交换格式，但展示/计价时要去重 |
| Langfuse `usage_details` | 每个 key 是**互斥桶**；`input` 不含 `input_*`，`output` 不含 `output_*`；`total` 是求和 | 适合作为内部存储口径 |
| LangSmith / Braintrust | 都提供 input/output 子类（cache、reasoning）与自定义单价；LangSmith UI 另分 "Other" 成本；Braintrust 可按 `promptUncached/cached/cacheCreation/completion` 分量查询 | 支持把工具/自定义成本并入 | 

**建议的规范桶**（与 §4 一致）：`input_uncached`、`cache_read`、`cache_write`、`output_text`、`reasoning`。派生：`input_total = input_uncached + cache_read + cache_write`，`output_total = output_text + reasoning`。这样既能与 OTel 的“含缓存/含推理”属性互转，又能保证 `sum(桶)` 不重复。评估/工具成本用额外 `kind`，不能用 token 桶硬塞。另一条约定：Langfuse 自 2026-11-06 起不再从输入/输出文本估算 token，必须以 provider usage 或显式 ingestion 为准；不能用估算补成本缺口。 [12]

**其他约定**：
- **重试不是 token 类型**，是新的调用/新的 span；重试上限、失败调用和最终成功调用必须能被同一任务聚合。平台不会自动把重试跨 trace 合并。
- **成本来源要标**：`provider`（响应里带）、`local`（自己按价格表算）；OTel 成本提案明确“记录时生效、不得用后来价格重算”，Langfuse/LangSmith 的成本也会在入库时固化。历史账单应保留价格表版本，而不是用当前价格重算。
- **价格表会漂移**：Langfuse 的默认价格随版本发布，自托管需升级；LangSmith 自托管同样在升级镜像/Helm 时更新内置价格，SaaS 才每日拉取；自定义模型需手动补价。Langfuse 支持按输入长度、model params、metadata 分档计价；LiteLLM 用社区 JSON 价目表，可覆盖。 [10][12][57]

### 3.2 成本归因粒度：平台到哪一层，缺哪一层

| 粒度 | 行业现状 | 关键限制 |
| --- | --- | --- |
| **调用/span** | 全部 tracing 工具支持；按模型/单价计算 | 调用级字段不统一（见 3.1），工具/图像/语音常另计 |
| **步骤/子任务** | 用 span / parent-child 表示；OpenInference/LangWatch/Datadog 等都支持 | 只有“有多级 span”的框架能自动做到；工具调用与子任务不是同一种东西 |
| **trace / thread / session** | Langfuse sessions、LangSmith threads、Helicone sessions、Phoenix sessions、Opik trace、LangWatch trace、Datadog sessions、TruLens conversation_id 等 | 跨重试的“任务”通常不是单个 trace；需要由业务自己建 task/run 实体 |
| **用户/标签/metadata** | Langfuse userId、Helicone user/custom properties、Portkey metadata、LangWatch/LangSmith/Braintrust 的 metadata/tags、New Relic 自定义属性 | 多数平台只是“可过滤维度”，不保证按用户/任务汇总时把全部子调用正确计入；LangSmith 明确要求子 run 带 thread 元数据才进线程汇总 |
| **任务（task）** | **没有平台原生定义**；需要用 trace 分组、thread、span attributes 或外部任务 ID 模拟 | retry、子代理、人工返工、记忆构建都是额外调用；平台不会知道它们属于同一任务 |
| **成功（success）** | 平台通常只有“分数/反馈”，没有“成功任务”语义；任务成功是评估结果或人工标注 | 成本与成功率的连接要靠外部 join；“每成功任务成本”不是现成字段 |

**每成功任务成本**：调研中唯一原生“把花费与结果关联”的是 **LangSmith 的 outcomes**（2026-11-18，public beta）：把 GitHub/GitLab PR 关联到 threads，按 PR 的 merged/open/closed 展示成本，并单独显示未归因花费。它只覆盖编码 Agent，不是通用任务成本。Braintrust 可以用 SQL 的 `estimated_cost()` 与 scores 自己算；Langfuse 有 Metrics API 可聚合 cost/score，但需要自行定义成功指标；第三方用 Braintrust 对 1,781 条 agent trace 的分析也表明“cost per task 与 cost per success 对配置的排序不同”。**结论：通用任务必须先由 sujinn 定义成功事件，再算 `总成本 / 成功任务数`。** [11][12][18][59]

### 3.3 现有工具的明确缺口（对 sujinn 最相关）

| 缺口 | 现状与证据 | 对 sujinn 的影响 |
| --- | --- | --- |
| **只算模型 token，工具/API 另算或没有** | LangSmith 有 "Other" 自定义成本；Opik 支持按次/按单位的 web search、图片、视频、GPU；Langfuse 仅 generation/embedding 观测计成本；大多数网关只覆盖 LLM 请求 | 搜索、OCR、文件解析、浏览器、MCP 工具、存储等费用会被低估；必须为 tool 建 `usage.recorded(kind=tool)` |
| **评估/评委成本混入或漏算** | Athina 文档直言每条生产日志跑 5–10 个 eval 时，评估成本可能高于任务本身；各平台成本面板通常把 judge 调用按 LLM 调用计入，但不区分 scope | sujinn 必须把 `scope=eval` 的产品成本排除；同时报告评估成本，防止“便宜模型+贵评委”的假优化 |
| **记忆构建/维护成本不进入任务账本** | 平台只看到调用的 token；记忆抽取/整合、embedding、rerank 是另一批调用 | deep-02 要求边际/全摊两种口径；sujinn 记忆整合目前还完全未抓取 [5] |
| **人工接管/等待/时延/耗电无人统计** | 所有平台都只有 token/延迟/分数；没有“人工分钟”或设备耗电字段 | 手机产品的真实成本被低估；需自建 `human_min`、P50/P90 时延、电量/时长 |
| **只统计成功样本** | 平台展示的是 trace 级成本；失败 trace 一般仍在，但按“成功任务”过滤要自己做，没有默认分母 | 必须用全部发起任务的成本做分子、成功任务做分母；失败/预算耗尽不能剔除 |
| **没有方差、置信区间、pass^K、预算—成功曲线** | 平台图表给均值/分布；固定预算多臂对照需要外部实验框架。LiteLLM/Portkey 的预算、Langfuse 告警、LangSmith evaluator spend limit 都是**费用上限/告警**，不是“每个任务固定预算并停止”的实验协议 | 应按 deep-02 §4.4 自建预算上限与停止规则；否则无法回答“同预算下记忆/多试哪个值” |
| **人民币、峰谷价、缓存写溢价没有统一支持** | 平台价目表多为 USD、按 provider 公布价；峰谷时段价（如 DeepSeek 空闲折扣）需靠 metadata 分档或自定义价；调研未见原生“按时段”价格 | sujinn 应默认 CNY、带生效时间与时段条件的价格表；不能用 USD 内置价直接算 C 端毛利 |
| **成功定义与验收不可见** | 平台不知道“任务验收标准”；LangSmith outcomes 依赖外部 PR 状态，其他平台靠用户打分 | sujinn 的 `subtasks.accept`、`task.all_done` 应直接产生 `task.outcome`，形成唯一成功事实源 |

**评估与人工反馈能力并不缺**：LangSmith/Langfuse/Braintrust 都具备离线实验、在线评估、人工标注；Langfuse 的 annotation queue、用户反馈和“human vs AI 一致率”说明它已把人工校准做进产品。差的是**把成功与成本在同一任务上对齐**，不是缺评测界面。 [8][12][14][19][48]

**导出/可移植性**：
- 最可移植的是 OTel/OpenInference 属性（但各家有自己的扩展）；Langfuse、LangSmith、Braintrust、LangWatch、Datadog、AgentOps、Athina、Respan 都提供 API/SDK 查询，Langfuse 还有 Metrics API；Braintrust 用 SQL；New Relic 用 NRQL；Athina 有 GraphQL；Helicone 的导出在付费档。 [7][12][18][22][25][43][46][49][50][51][53]
- Phoenix 用 SQLite/Postgres 本地存储；Langfuse 自托管依赖 ClickHouse/Postgres/Redis/S3，迁出成本高。
- **未能核实**所有平台“原始 token 数据/提示词”的批量导出期限与是否付费限制；采买前需按隐私和数据留存再核对。

## 4. 建议的日志字段与事件 schema（可直接实现）

设计原则：**以 OTel 命名向外兼容，以互斥桶向内计价，以 micro 整数存钱，以任务为结算单位，以事件为唯一事实源**。参考 OTel GenAI、Langfuse 的 usage/cost 语义与 deep-02 §4.8 的最低字段。 [1][2][5][12]

### 4.1 两个新事件（沿用现有 events 表：ts/kind/task_id/subtask_id/data）

**A. `usage.recorded`：每个计费调用一条（LLM、embedding、工具、图像/音频、judge 都算）。失败调用也要有记录。** [5][12]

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
  "model": "deepseek-v4",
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
  "cost": {
    "currency": "CNY",
    "amount_micros": 123456,
    "source": "local",
    "price_table": "sujinn-prices-2026-12-27",
    "components": {
      "input_uncached": 44000, "cache_read": 70000, "cache_write": 0,
      "output": 8000, "reasoning": 1456, "tool": 0, "other": 0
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

字段约定：
- `usage` 必须是互斥桶；`total = input_uncached + cache_read + cache_write + output_text + reasoning`。不允许把 `reasoning` 再加到 `output_total` 之外重复算钱。
- `kind` ∈ `llm|embedding|tool|image|audio|judge|memory|other`；`scope` ∈ `product|eval|memory_build`。`task_id`/`subtask_id` 用 events 列，`attempt_id` 用来把多次调用归到一次重试。
- `cost.source` ∈ `provider|local`；`currency` 必填（建议 CNY）；`amount_micros` 为整数（1 元 = 1,000,000），保留 4–6 位小数精度；禁止用浮点元直接累加。
- 同时保留 `price_table` 与 `model_version`。价格表有 `effective_from` 和可选的 `time_of_day`/`service_tier`；历史事件的金额不再重算。
- 工具事件把 `kind` 设为 `tool`，`tool_name`、`call_id` 必填；可填 `billable_units`（如 1 次搜索）。`purpose` 用 `plan|act|verify|retrieve|extract|consolidate|judge|memory` 与 deep-02 对齐。
- **若上游只给累计总数**（当前 ACP 的 `UsageUpdate` 只有总 token）：先写 `kind=llm`、只有 `usage.total` 的事件，并加 `usage_split_known:false`；不要用输入/输出比例拍脑袋拆。等适配器能取到 provider 的分项后再补精确账；这部分成本在报表中标“未分项”。[5][12]
- **重试与子代理**：每次新调用都是新的事件，用同一 `task_id`/`attempt_id` 聚合；子代理用 `parent_span_id` 或 `agent_role` 区分，不新建“多 Bot 计费体系”。

**B. `task.outcome`：任务结算事件，幂等，只在任务进入终态/验收完成时写一次。**

```json
{
  "schema_version": 1,
  "task_id": "t_...",
  "outcome": "accepted",
  "success": true,
  "success_basis": "all_subtasks_accepted",
  "accepted_at": 1798391000000,
  "completed_at": 1798391200000,
  "tokens": { "input_uncached": 0, "cache_read": 0, "cache_write": 0,
              "output_text": 0, "reasoning": 0, "total": 0 },
  "cost_micros": { "product": 0, "memory_build": 0, "eval": 0 },
  "cost_currency": "CNY",
  "attempts": 3,
  "subtasks": 5,
  "budget_exhausted": false,
  "failure_class": null,
  "human_min": 0
}
```

- `outcome` ∈ `accepted|failed|cancelled|budget_exhausted|interrupted`；`success` 仅在 `accepted` 为 true。`success_basis` 显式写出判定（`all_subtasks_accepted`、`human_accepted`、`merged` 等），避免以后争论“验收算不算成功”。建议：**默认 success 取“全部子任务被验收”（对应现有 `task.all_done`），`merge/keep` 单独记交付状态**；若产品要求“必须合并才算成功”，改 `success_basis` 并用同一事件，绝不改变旧事件的解释。
- 现有 `subtasks_accept` 在剩余子任务为 0 时已发出 `task.all_done`；在此处追加 `task.outcome(success=true)` 最自然。`tasks.cancel`、`tasks.merge(discard)`、预算暂停/失败路径要发 `success=false`。重复验收/重复事件必须幂等。
- `cost_micros` 的分组要能解释：`product`（模型+工具+记忆读取）与 `memory_build`、`eval` 分开；人工/时延/电量如采集则进 `human_min`/`wall_ms`/`energy_mwh`（未来字段，非必填）。

### 4.2 对现有表的最小迁移

| 现有对象 | 建议改动 | 说明 |
| --- | --- | --- |
| `events` | 无需改结构；新增 `usage.recorded`、`task.outcome` 两种 kind | 事件表已有 ts/kind/task_id/subtask_id/data；`attempt_id` 放 data 足够。不要为了成本给 events 加列 |
| `attempts` | 保留 `tokens`（兼容旧 UI），新增 `input_tokens`、`output_tokens`、`cache_read_tokens`、`cache_write_tokens`、`reasoning_tokens`、`cost_micros`、`cost_currency`、`price_table`；`try_attempt` 时快照 `provider`/`model` | **停止用 `MAX(tokens)` 作为预算依据**；改由 `usage.recorded` 聚合回填。现有 `attempts.tokens` 是“累计总数取 MAX”，会丢掉分项且无法算钱 [5][12] |
| `subtasks` / `tasks` | 成功不新增字段（由 `task.outcome` 定义）；如需快速查询可加视图 `task_costs`，不要在多个表重复存同一金额 | 保持单一事实源，避免事件与表不一致 |
| `settings` | 新增 `budget.task_cost_micros`、`budget.daily_cost_micros`（整数 micro CNY，0=关闭）；保留 token 预算作为硬兜底；增加 `pricing.table_version` 只读设置 | 沿用当前 `settings.rs` 的 int 注册风格；预算判断逻辑与 `budget.task_tokens`/`daily_tokens` 相同 |
| `budget.exceeded` 事件 | 在 data 增加 `spend_micros`、`tokens`、`currency`、`attempt_id`、`price_table`；scope 支持 `"task"|"daily"|"cost"`；触发后仍按现有方式暂停任务/停止派发 | 现有 payload 只有 `scope/limit`，不足以审计“超了多少” [5] |
| Lead / 记忆整合 | 复用 `usage.recorded`：Lead 回合用 `scope=product`（无 task_id 时可 task_id=null）；记忆整合调用用 `scope=memory_build`；评估用 `scope=eval` | 当前 `lead.rs:396` 直接丢弃 `WorkerEvent::Usage`；记忆整合通过 headless DSH，未记录 token。这两处不补，成本永远低估 [5][12] |
| Adapter | 需要 DSH/ACP 返回分项 usage（input/output/cache/reasoning）或 provider 的 cost；若只有总量则标 `usage_split_known=false`；Lead 也要透传 Usage | 这是仅靠平台无法解决的上游数据缺口，应作为独立工单 |

### 4.3 指标命名与口径（建议直接作为报表定义）

| 指标 | 定义 |
| --- | --- |
| `cost.product.micros` | 所有 `scope=product` 的 `usage.recorded.cost.amount_micros` 之和（含失败、重试、取消） |
| `cost.per_successful_task.micros` | `cost.product.micros / max(count(task.outcome.success=true), 1)`；**分子含所有运行，分母只算成功任务**；不要把 `cost.eval`/`cost.memory_build` 混入产品口径，另报边际/全摊 |
| `cost.tool.micros` / `cost.eval.micros` / `cost.memory_build.micros` | 按 `scope` 与 `kind` 分开；`cost.tool` 是 `product` 的子集，与其他子集并列展示时不要重复相加 |
| `task.success_rate` | `success task.outcome / 全部终态 task.outcome`；需同时报告 n 与失败分类 |
| `task.retry_rate` | `sum(max(attempts-1,0)) / 任务数`；多次重试的成本已计入分子 |
| `budget.exhausted_rate` | `budget_exhausted=true` 的任务占比；这是“失败”的一种，不可从成功率分母剔除 |
| `cache.hit_rate` | `cache_read / (input_uncached + cache_read + cache_write)`；若 provider 口径不同，报表注明 |
| `tokens.per_task.*` | input/output/cache/reasoning 分项的单任务均值与 P50/P90；同时报 `reasoning/total` |
| `latency.p50_ms` / `latency.p90_ms` | 任务 wall time；与 tokens 并列，避免“更便宜但更慢/更耗电”被忽略 |

所有成本报表建议固定输出：`price_table` 版本、币种、时间窗口、是否包含 eval/memory_build、成功判定版本。与 deep-02 一致：**失败样本、预算耗尽、人工接管都进成本分子；成功任务进分母；报告用 CI/分位数，不只报均值。** [5]

### 4.4 与现有 events/tasks/budget 的对应关系（一句话版）

- `worker.status{phase:"usage",tokens}` 是旧的**总量**事件：保留读取兼容；新逻辑停止写入并双写/迁移到 `usage.recorded`（旧的不能再补齐 token 类型）。
- `attempts.tokens` = 旧的“单次尝试累计 token”；新报表用 `usage.recorded` 对 `attempt_id` 求和，`attempts.tokens` 仅用于旧 UI。
- `task.all_done` = 现有“全部子任务验收”点；旁边增加 `task.outcome`（供成本/成功率统计），不改变它的语义。
- `budget.task_tokens`、`budget.daily_tokens` = 现有 token 预算；新增 `budget.task_cost_micros`、`budget.daily_cost_micros` 并行；触发条件与暂停/通知逻辑复用 `enforce_task_budgets()` 与 `daily_budget_exceeded()`。 [5]

## 5. 对 sujinn 的取舍

1. **主路径：不要引入“手机端观测平台”。** 直接在现有 SQLite `events` 上实现 §4 的账本与两个事件，UI 用现有 RPC/事件流展示。这样数据不出设备、无额外容器、可离线、且和现有预算/任务状态机同源。**推荐度：最高。**
2. **成本口径与价格表用“自持 + 可替换”**：以 `micros + 币种 + 价格表版本` 为唯一账本；价格表可以导入/参考 LiteLLM 的 MIT 模型价目 JSON（需署名/许可保留），但不要把 LiteLLM 网关作为手机运行时依赖；DeepSeek 峰谷价、国产模型 CNY 价、缓存写折扣必须显式进分时/分档价格表。**不要把内置 USD 价当作实付金额。**
3. **开发机评测后台（可选）选 Langfuse 自托管**：只有在你需要“人类看板 + 离线实验 + 在线评估 + 标注队列”时才值得；有 MIT 核心、trace/session/user/tags、成本、数据集、在线 judge、人工反馈，是功能最完整且许可最干净的自托管选择。最低运行栈即 ClickHouse/Postgres/Redis/S3，**不适合手机，适合开发机/测试机**；若只做临时 trace 调试，Phoenix 单容器 SQLite 更轻，但记住它是 Elastic License 2.0、且在线生产评估/告警弱。 [13][25][35]
4. **评测框架**：Promptfoo（MIT、YAML、CI、成本断言）或 DeepEval（Apache-2.0、pytest 指标）用于离线回归；Ragas 只适用于 RAG 指标。它们都**不负责**任务成本账本和验收，必须与 sujinn 自己的 `task.outcome` 对齐。Promptfoo 已被 OpenAI 收购，Ragas 仓库转属，长期维护风险应记录在案。 [36][37][38][41][42]
5. **不要选作主系统**：LangSmith、Braintrust、Athina、Datadog、New Relic、Respan、W&B Weave 的托管服务，除非你接受数据出境/云端账单；它们更擅长团队评测与生产观测，但手机本地产品的合规/离线要求使其不成立。LangSmith/Braintrust 虽强，自托管也在 Enterprise 档；Weave 服务端闭源且需授权。 [9][17][33]
6. **实施顺序**：先补 Lead/记忆/适配器的用量抓取（否则做什么平台都少算）→ 写 `usage.recorded` 与 `task.outcome` → 用现有 `events` 做成本视图与 ¥/成功任务 → 加成本预算 → 再接入 Langfuse/评测框架导入导出。这个顺序与 deep-02 的“先评测集、再记忆和移动端投入”一致。 [5]

**在“任务成本 + 成功率”上的最终判断**：平台可以提供**成本采集与评测界面**，但“成功”必须由 sujinn 的验收事件产生，“成本 ÷ 成功”必须由 sujinn 自己的口径计算；最合适的方案是“**sujinn 本地账本（唯一事实源）+ Langfuse（可选开发机评测后台）+ OTel 兼容导出**”，而不是把某个平台当核心。

## 6. 未验证与风险

1. **未实测**：没有安装/运行任何一个平台，也没有在 sujinn 设备上验证 Langfuse/Phoenix 的资源占用；“不适合手机”是依据其依赖栈和部署文档的判断，不是手机基准。
2. **规范仍在变**：OTel GenAI 仍是 Development，成本属性 PR #443 在 2026-11 仍开放；即使未来合并，LangSmith/Langfuse/Datadog 等也未必立刻采用。锁定自持 schema 比追 semconv 更稳。 [1][2][3]
3. **上游数据缺口**：当前 DSH/ACP 适配器只拿得到累计总 token；如果上游始终不给 input/output/cache/reasoning 分项，准确计价不可能。不能靠“按输入输出比例估算”伪装成账单；应先标 `usage_split_known=false` 并推动上游补分项。 [5][12]
4. **价格与汇率**：所有价格是 2026-12-28 公开页；国产模型峰谷价、缓存写溢价、分档输入价变化快，需在采购/上线前复核；本报告未折算 USD→CNY，也未计算订阅毛利。
5. **“每成功任务成本”的比较**：各平台语义不同；第三方博客/hand-on 结果（如 Braintrust 上 trace 分析）不能直接作为 sujinn 的基准；成功判定会极大影响数字。 [59]
6. **许可证边界**：Phoenix 是 Elastic License 2.0（source-available），对外托管/再分发有限制；Weave 服务端不是 Apache-2.0；Braintrust 控制面始终由厂商运营；LangSmith 自托管仅 Enterprise。把工具代码嵌入 sujinn 之前要做许可证审计，不能只看“开源”。 [9][17][25][33]
7. **团队/数据设施成本**：Langfuse/Opik 自托管虽然软件免费，但 ClickHouse/Postgres/Redis/S3 与运维成本未被“开源免费”覆盖；小团队未必比 SaaS 便宜。 [13][35]
8. **平台变更风险**：Helicone 已公告归属 Experiential Labs，托管新注册状态未能核实；Promptfoo 被 OpenAI 收购；Ragas 仓库易主；Weave 已并入 CoreWeave Forge 计费。锁定 API/导出格式前需复查。 [22][29][38][42]
9. **人工反馈与隐私**：用户 ID、提示词、文件内容进日志会带来 PII/合规风险；即使用自托管也要脱敏；观测平台不解决手机本地“用户拒绝上传”的约束。
10. **未解问题**：(a) sujinn 的“成功”最终按验收（accepted）还是合并（merged）算？这需要产品定义，否则 ¥/成功任务会有两种数字；(b) 在手机端是否值得为错误诊断保留完整原始 trace，还是只在本地保存加密/采样的事件与 hash，目前没有性能/存储数据支撑。

## 7. 来源清单

**OTel / 约定**

1. OpenTelemetry `semantic-conventions-genai` registry（含 `gen_ai.usage.*`、`gen_ai.usage.cost.*` 定义，commit 7452221），访问 2026-12-28 — https://raw.githubusercontent.com/open-telemetry/semantic-conventions-genai/7452221bda5ecb4a6f10ebb4d6b1fda9870e3074/docs/registry/attributes/gen-ai.md
2. OTel GenAI PR #374 “Fix usage metrics… cache usage”（merged 2026-09-22）— https://github.com/open-telemetry/semantic-conventions-genai/pull/374 ；Issue #76（2026-01-27）— https://github.com/open-telemetry/semantic-conventions-genai/issues/76
3. OTel GenAI PR #443 “Add per-operation cost conventions”（opened 2026-08-09，截至 2026-11 仍开放）— https://github.com/open-telemetry/semantic-conventions-genai/pull/443
4. base14《OpenTelemetry GenAI metrics reference》（2026-12-10，核对 v0.1.0：26 个指标无成本指标）— http://docs.base14.io/guides/ai-observability/opentelemetry-genai-metrics-reference/
5. sujinn 源码（2026-12-28 读取）：`crates/sujinn-adapters/src/dsh.rs`（UsageUpdate→总 token）、`crates/sujinn-server/src/orchestrator.rs`（MAX(tokens)、预算、task.all_done）、`crates/sujinn-server/src/lead.rs:396`（丢弃 Usage）、`crates/sujinn-core/src/events.rs`、`crates/sujinn-core/src/db.rs`、`crates/sujinn-proto/src/methods.rs`、`crates/sujinn-core/src/settings.rs`、`docs/design-v1.md:660`

**LangSmith**

6. LangSmith Metadata parameters（`ls_provider`/`ls_model_name`，2026-12-22）— https://docs.langchain.com/langsmith/ls-metadata-parameters
7. LangSmith Cost tracking（Input/Output/Other、自定义价格、thread 元数据要求，访问 2026-12-28）— https://docs.langchain.com/langsmith/cost-tracking
8. LangSmith Evaluation concepts（离线/在线、人工/代码/LLM 评委，访问 2026-12-28）— https://docs.langchain.com/langsmith/evaluation-concepts
9. LangSmith Plans and Pricing（Plus $39/席/月、10k traces，访问 2026-12-28）— https://www.langchain.com/pricing
10. LangSmith 支持文档：自托管价格更新需升级镜像/Helm（2026-11-11）— https://support.langchain.com/articles/5113107391-adding-pricing-for-new-or-unreleased-llms-in-langsmith-cost-tracking
11. LangSmith《Now track spend by outcome》（2026-11-18）— https://www.langchain.com/blog/langsmith-coding-agents-roi

**Langfuse**

12. Langfuse Token & Cost Tracking（互斥桶、自定义模型定义/分档、成本注入优先、仅 generation/embedding，访问 2026-12-28）— https://langfuse.com/docs/observability/features/token-and-cost-tracking
13. Langfuse Self-hosted pricing（MIT；Enterprise 功能，访问 2026-12-28）— https://langfuse.com/pricing-self-host
14. Langfuse Evaluation Overview（在线生产 + 离线实验、标注、CI，访问 2026-12-28）— https://langfuse.com/docs/evaluation/overview
15. Langfuse Sessions / User Tracking（sessionId、userId 按用户汇总成本；访问 2026-12-28）— https://langfuse.com/docs/observability/features/sessions 、https://langfuse.com/docs/observability/features/users

**Braintrust**

16. Braintrust Pricing（Starter/Pro/Enterprise，访问 2026-12-28）— https://www.braintrust.dev/pricing
17. Braintrust Deployment options（control plane；BYOC/self-hosted，2026-10-29）— https://www.braintrust.dev/docs/admin/deployment/index
18. Braintrust SQL Examples（`estimated_cost()`、缓存/推理成本分量，2026-12-24）— https://docs.braintrust.dev/reference/sql/examples
19. Braintrust Human Review（人工标注，2026-12-24）— https://docs.braintrust.dev/annotate/human-review/index
20. `autoevals` MIT 及 Braintrust 平台闭源见 Atlan 综述（2026-10-12，二手）— https://atlan.com/know/ai-agent/ai-agent-evals/what-is-braintrust/

**Helicone**

21. Helicone Cost Tracking（Gateway vs best-effort；Model Registry；sessions，访问 2026-12-28）— https://docs.helicone.ai/guides/cookbooks/cost-tracking
22. Helicone Pricing（Hobby/Pro/Team、Experiential Labs 公告，访问 2026-12-28）— https://www.helicone.ai/pricing
23. Helicone Open Source（Apache-2.0，访问 2026-12-28）— https://docs.helicone.ai/references/open-source.md

**Arize Phoenix / AX**

24. Phoenix Cost Tracking（trace/session/experiment/project、自定义价格，2026-12-16）— https://arize.com/docs/phoenix/tracing/how-to-tracing/cost-tracking
25. Phoenix Self-Hosting FAQ / License（免费自托管、Elastic License 2.0，2026-10-14/22）— https://arize.com/docs/phoenix/resources/frequently-asked-questions/can-i-use-phoenix-locally-from-a-remote-jupyter-instance
26. Phoenix Annotations（人类/用户反馈，2026-12-16）— https://arize.com/docs/phoenix/tracing/concepts-tracing/annotations-concepts
27. Arize AX Pricing（Free 25k spans、Pro $50/月，2026-03/12）— https://arize.com/pricing/
28. Comet 对比文章（第三方：Phoenix 缺生产监控/在线评估/告警/标注队列，2026-05-27）— https://www.comet.com/site/blog/ai-observability-tools/

**W&B Weave**

29. CoreWeave Forge Pricing（Weave：Free 1GB、Pro $60/月含 1.5GB、$0.10/MB）— https://www.coreweave.com/forge-pricing
30. Weave 成本追踪（custom add_cost、prompt/completion 单价，2026-09-30）— https://docs.coreweave.com/products/wandb/weave/guides/tracking/costs
31. Weave Feedback（人工标注/feedback，2026-10-02）— https://docs.wandb.ai/weave/guides/tracking/feedback
32. Weave Custom Monitors（生产被动评分，2026-06-29）— https://docs.wandb.ai/weave/guides/evaluation/custom-monitors
33. Langfuse 对比 W&B Weave（Weave 服务端闭源、SDK Apache-2.0、自管理需授权；2026-12-23）— https://github.com/langfuse/langfuse-docs/blob/main/content/resources/engineering/langfuse-vs-wandb-weave.mdx

**Opik / Promptfoo / DeepEval / Ragas**

34. Opik Cost Center（cache read/write、自定义费率，2026-12-17）— https://www.comet.com/docs/opik/tracing/advanced/cost-center
35. Opik README（Apache-2.0、全平台自托管、在线评估，2026-10-30）— https://github.com/comet-ml/opik/blob/main/README.md
36. Promptfoo Cost 断言（cost 阈值；2026-12-27）— https://www.promptfoo.dev/docs/configuration/expected-outputs/deterministic/
37. Promptfoo Pricing（Community/Enterprise，访问 2026-12-28）— https://www.promptfoo.dev/pricing/
38. Promptfoo 被 OpenAI 收购（2026-03-09）— https://www.promptfoo.dev/blog/promptfoo-joining-openai/ ；OpenAI 公告 — https://openai.com/index/openai-to-acquire-promptfoo/
39. Confident AI Pricing（Starter $200、Team $2,000，访问 2026-12-28）— https://www.confident-ai.com/pricing
40. Confident AI Latency & Cost Tracking（手动/自动成本，访问 2026-12-28）— https://documentation.confident-ai.com/docs/llm-tracing/latency-and-cost-tracking
41. DeepEval GitHub（Apache-2.0；TokenBudgetMetric PR #2892 2026-07-15 仍开放）— https://github.com/confident-ai/deepeval
42. Ragas GitHub（Apache-2.0，仓库现属 vibrantlabsai）— https://github.com/vibrantlabsai/ragas

**AgentOps / LangWatch / Athina / Respan**

43. AgentOps 官网定价（Basic 5k events、Pro $40 起，访问 2026-12-28）— https://www.agentops.ai/ ；自托管文档 — https://docs.agentops.ai/v2/self-hosting/overview ；公开 API（只读 traces/spans）— https://docs.agentops.ai/v2/usage/public-api
44. AgentOps GitHub（MIT，访问 2026-12-28）— https://github.com/AgentOps-AI/agentops
45. AgentOps issue #1462（工具成本无货币单位，2026-09-25）— https://github.com/AgentOps-AI/agentops/issues/1462
46. LangWatch Tracking LLM Costs（input/output/cached/reasoning、350+ 模型、OTel 属性，2026-12-23）— https://langwatch.ai/docs/integration/typescript/tutorials/tracking-llm-costs
47. LangWatch 新定价（€29/席、200k events 免费、$1/100k；2026-02-20）— https://langwatch.ai/blog/new-pricing-ai-growth-shouldn%e2%80%99t-increase-your-bill
48. LangWatch 全平台 Apache-2.0（2026-05-31）— https://langwatch.ai/blog/langwatch-monthly-drop-may-2026 ；Annotations（2026-12-27）— https://langwatch.ai/docs/annotations/overview
49. Athina Pricing（Free 10k logs、Pro 定制）— https://docs.athina.ai/pricing/overview ；在线评估/成本提示 — https://docs.athina.ai/evals/how-do-online-evals-work
50. Respan 更名（2026-02-13/20）— https://www.respan.ai/docs/changelog/changelog/2026/2/13 与 https://www.respan.ai/blog/introducing-respan ；定价 — https://www.respan.ai/pricing ；可观测性 — https://www.respan.ai/ai-observability

**Datadog / New Relic / TruLens / OpenLLMetry / LiteLLM / Portkey**

51. Datadog LLM Observability Cost（自动/手动成本，2026-12-22）— https://docs.datadoghq.com/llm_observability/investigate/cost/ ；OTel 属性映射（cache/reasoning，2026-12-18）— https://docs.datadoghq.com/llm_observability/instrument/otel_instrumentation/ ；Annotation queues（2026-09-17）— https://docs.datadoghq.com/llm_observability/investigate/annotation_queues/
52. Datadog Pricing（Agent Observability：Free 40k spans、Pro $160/月含 100k、$3.50/10k）— https://www.datadoghq.com/pricing/
53. New Relic AI Monitoring（token/production evals，2026-11-27/访问）— https://docs.newrelic.com/docs/ai-monitoring/advanced-ai-observability/evaluations ；token 花费按 feature/customer — https://newrelic.com/info/ai-observability-that-ties-token-spend-to-features-and-customers ；pricing — https://newrelic.com/pricing
54. TruLens（MIT、per-step token/cost）— https://www.trulens.org/ ；多轮 conversation_id（2026-08-06）— https://www.trulens.org/blog/2026/08/06/track-and-evaluate-multi-turn-conversations-with-trulens/ ；OTel 约定（`ai.observability.cost.*`）— https://github.com/truera/trulens/blob/main/docs/otel/semantic_conventions.md ；GitHub license — https://github.com/truera/trulens
55. OpenLLMetry / Traceloop Pricing（Apache-2.0、50k spans 免费）— https://www.traceloop.com/pricing
56. LiteLLM Token Usage & Cost（`response_cost`、自定义价目、budget、spend by key/user/team/org）— https://docs.litellm.ai/docs/completion/token_usage
57. LiteLLM Custom LLM Pricing（2026-12-15）— https://docs.litellm.ai/docs/proxy/custom_pricing ；cache/reasoning 定价 PR #40174（2026-09-07）— https://github.com/BerriAI/litellm/pull/40174 ；License（MIT）— https://github.com/BerriAI/litellm/blob/main/LICENSE
58. Portkey Request metadata（user/session/trace/tenant/feature；2026-12-11）— https://docs.portkey.ai/docs/guides/use-cases/metadata-use-cases ；Feature comparison（2026-12-11）— https://docs.portkey.ai/docs/product/product-feature-comparison ；GitHub MIT（访问 2026-12-28）— https://github.com/Portkey-AI/gateway
59. Hugging Face《How to actually evaluate AI agents at scale》（用 Braintrust 分析 cost per task 与 cost per success 排序不同，2026-06-24）— https://huggingface.co/blog/darubberduckiee/using-braintrust-to-eval-agentic-setups

> 事实核对提示：本报告优先引用官方文档与代码；标“未能核实”的包括 Helicone 新托管注册状态、Opik Cloud 的具体额度、AgentOps 内置离线评估、Athina 人工审核、Respan 人工评估、TruLens 成本定价来源、Portkey 官方托管价格、部分“导出”限制。所有这些在采购/接入前应按当时官方页复核。
