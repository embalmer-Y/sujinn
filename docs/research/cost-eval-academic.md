# 学术/基准中的成本感知 Agent 评测：方法与指标（2024–2026）

> 调研日期：2026-12-28（Asia/Shanghai）。主题：成本感知评测、成本口径、统计可信度，以及它们对 sujinn（手机本地单主 Bot、30–50 任务评测）的可移植性。
> 证据强度：**强**＝正式发表/会议论文或多来源一致；**中**＝单篇论文、单一基准或预印本；**弱**＝二手转引、未核实或推断。
> 本文不修改其他文件，未复现论文实验；所有“对 sujinn 的建议”都需要本地实验验证。

## 0 结论速览

1. **[强] 学术界已把“成本”从附属指标提升为与准确率并列的评测对象。** AI Agents That Matter 提出成本受控评估和准确率-成本 Pareto；Cost-of-Pass（ICLR 2026）把“每成功任务成本”形式化。[S1][S2]
2. **[强] “每成功任务成本”最合适的形式化定义是 cost-of-pass：`v = C / R`。** C 为一次尝试的期望成本，R 为一次尝试的成功概率；R=0 时成本为无穷，并可用人类专家成本作为基线。[S2]
3. **[强] 但主流基准仍缺完整成本记录。** 2026 年系统综述检查 17 个代表性 Agent 基准，**0/17 报告完整、标准化的 run-cost 记录**；同时 SWE-bench 官方榜单已有 `Avg. $` 列，Terminal-Bench 报告 cost/token，HAL 报告成本。[S10][S14][S15][S6]
4. **[强] 失败、重试、被丢弃的步骤必须计入；否则“每任务成本”和“每成功任务成本”会给出相反结论。** 一项对照研究中，某模型 code mode 每任务贵 54%，但每成功任务贵 101%，因为它解决的问题更少（46 vs 60/62）；另一项研究中 12.5% 的计算花在后来被放弃的步骤上。[S8][S27]
5. **[强] 成本报告的误差可达一个数量级。** 重算 HAL 公开轨迹时，published 与 standardized token 成本之比中位数 1.00、95 分位 5.00、最大 11.7 倍（缓存 token 重复计数）；不计缓存的 token 分析会让 3/6 个模型的成本差反号；改缓存断点让同一个评测矩阵便宜 3.4 倍；执行顺序可让成本变 1.75–3.82 倍。[S7][S8]
6. **[强] 固定预算成功率和每成功任务成本要同时报告。** EMNLP 2026 用 token 匹配的预算比较在线记忆/技能模块，普通基线常打平或更好；BCAS 将工具调用与 token 预算作为硬约束。前者是统计上更稳定的实验主指标，后者是单位经济的北极星。[S3][S5]
7. **[强] 30–50 个任务的效应检出能力有限。** SWE-bench Verified Mini 的 48 个任务，最佳分辨率下限 12.5pp，80% 功效需要 20.7pp；7 个基准的 35 个 accuracy-cost Pareto 前沿步骤中 27 个统计上不可分辨。[S7] 40 任务×8 次约可检出 11pp，50×8 约 10pp，30×8 约 13pp。[S20][S7]
8. **[强] “成本前沿”本身是估计值，不是观测值。** 5 次 rollout/task 时，17.6% 的朴素“X 支配 Y”判断是错的；引入认证后降到 1.3%；真实前沿上 27% 的支配判断在 P≥0.9 下不成立。按仓库聚类后准确率区间放宽 1.94 倍；均值成本在重尾难度下失效，中位数成本有小样本偏差。[S19]
9. **[中] 可靠性指标与成本是两条线。** τ-bench 的 pass^k 衡量多次尝试的稳定性，但其主指标没有成本；AgentBench 报任务成功；HELM 的效率是模型级去噪推理时间和训练 CO₂，不是 Agent 任务账单。[S12][S13][S11]
10. **[中] 评委/评测本身要花钱。** PaperBench 估计 o1 IterativeAgent 12 小时 rollout 约 $400/篇，20 篇一轮约 $8000；o3-mini SimpleJudge 评分再加约 $66/篇（PaperBench Code-Dev 约 $10/篇）。Agent-as-a-Judge 声称比人评省 97.64% 成本，但仍是模型评审，有自身偏差和重跑噪声。[S23][S22]
11. **[中] 对 sujinn 的落点：主经济指标用 `CPS@B`（固定预算下每成功任务全摊成本），主统计检验用 `success@B`；二者同表。** 30–50 任务按 40×8 或 50×8 设计，任务级配对检验/聚类 bootstrap；移动端额外单列人工、设备能耗、热和时延。不要直接搬云端大基准的成本数字和 pass^k 实验。[S1][S2][S7][S8]
12. **[方法学] 最需要避免的不是“没算模型费”，而是“算了一个看起来精确的错数”。** 先固定价格快照、日志口径、任务集、harness、顺序和预算，再谈比较；否则数字之间不可比。[S8][S7]

## 1 范围与方法

- **覆盖**：2024–2026 年成本感知的 Agent/LLM 评测，包括：成本-准确率联合评估（AI Agents That Matter、HELM、Cost-of-Pass）、预算受限/等预算对照（EMNLP 2026、BCAS、ACL SRW 2026）、成本报告型基准/榜单（HAL、SWE-bench、Terminal-Bench、Claw-SWE-Bench）、可靠性指标（τ-bench、AgentBench）、LLM 评委/人类成本（Agent-as-a-Judge、PaperBench、GDPval）、评测统计（Miller、Cost-Accuracy Frontiers、On Randomness、Beyond Leaderboard Ranks）、移动端（AndroidWorld 类效率指标、BlinkAgent）。
- **成本口径**：本文把“成本”视为向量：货币（元/美元）、token、步数/调用数、墙钟时间、人类分钟、设备能耗/热、评测与验收成本。**货币是其中最可比较的一维；但不是唯一一维。** 
- **检索**：约 9 次多查询 web_search（合计约 80 条查询）与 20 余次 web_fetch；优先会议/论文/官方 benchmark 页/官方代码。检索时点为 2026-12-28，访问日期以下均同。
- **纳入/排除**：纳入对成本与质量作联合比较、或给出可复用成本指标/统计方法的工作；排除只看排行榜排名、没有成本口径的二手转引。市场/竞品不在本文范围。
- **核对边界**：SWE-bench 官方榜单是动态页面，静态抓取未拿到表体，`Avg. $` 的详细口径**未能核实**；Terminal-Bench 榜单的 COST 是总量还是每任务量，**未能从官方页面文字核实**；Springer 的两篇综述正文返回 503，部分数字来自摘要/检索片段，已标注；2026 年多篇 arXiv 预印本尚未同行评审。无自复现。
- **与 deep-02 的关系**：deep-02 已给出 sujinn 的四臂统计方案；本文补充 2024–2026 学术成本口径、成本报告现状、成本测量本身的缺陷和移动端差异，不重复其全部统计细节。

## 2 主流方法对照

| 方法/基准 | 成本定义与口径 | 计入失败/重试？ | 统计与报告 | 已知缺陷 | 来源 |
|---|---|---|---|---|---|
| AI Agents That Matter (2024/25) | 推理美元成本（含多次调用）；联合优化准确率与成本；区分固定/可变成本 | 是：retry/warming 基线，失败尝试计入 | 5 次运行；准确率-成本 Pareto；附录有误差棒；指出 Agent 评测常无误差条 | 价格随时间变化；工具/人工未系统计入；未给完整成本记录 | [S1] |
| Cost-of-Pass (ICLR 2026) | `C(p)/R(p)`：生成正确解的期望货币成本；计入一次尝试的 token 费和“第三方 API/外部模块等额外费用” | 是：期望尝试次数 `1/R`；R=0 时无穷 | 逐问题/逐分布；人类专家成本基线；前沿 cost-of-pass | 假设尝试独立、单次成本恒定；忽略状态相关重试；人类工时估计不确定；无内存构建项 | [S2] |
| HAL (ICLR 2026) | token/API 成本、并行 VM 评测基础设施；公开全部日志 | 是（所有 rollout） | 21,730 rollouts，9 模型×9 基准；约 $40,000；2.5B token 日志 | 规模大、代表领域有限；成本口径不一致，重算最大差 11.7 倍；27/35 前沿步骤不可分辨 | [S6][S7] |
| SWE-bench Verified 官方榜单 | 2026 年榜单有 `Avg. $` 列；Bash-only 子榜统一用 mini-SWE-agent | 页面未说明；单次任务成本 | 500 实例；`% Resolved`；动态榜单 | 成本是否含重试/VM/多次 traj 未核实；仅软件工程；无方差/CI；均值成本重尾 | [S14] |
| Terminal-Bench 2.x/3.0 | 榜单列 `COST` 与 `TOKENS`；3.0 报告 cost-vs-pass-rate Pareto | 所有 task trials | 95% CI；3.0 为 74 任务；第三方复现文档记录 2.1 为 89 任务×5=445 trials、按任务聚类的 ±1 SE | COST 总量语义未核实；容器/GPU/联网环境；成本仅账单；3.0 版本漂移 | [S15][S31] |
| Claw-SWE-Bench (2026) | 成本、时长、tokens、turns、cache hit rate 一并报告 | 是 | 350 实例/8 语言/43 仓；Lite 80 实例；按模型×harness 对比 | 软件工程；成本细节未完全公开；无人工/设备成本 | [S16] |
| EMNLP 2026 token-matched | 固定总推理 token 预算；比较“同样预算多走步”的普通基线 | 是；记忆/技能模块的在线开销 | 4 个 WebArena 域×3 模型；token 匹配对照；WorkArena-L1 | 等预算在 token 上近似，非钱；技能模块缓存前缀效应未单列；任务为 Web | [S3] |
| BCAS (LREC 2026) | 显式工具调用预算与补全 token 预算；预算可见并门控工具使用 | 是；预算触顶即停 | 6 模型×3 问答基准；accuracy vs budget 网格；检索/规划消融 | 仅 QA/search；无人/时延/能量；预算是 token/调用，不是完整成本 | [S5] |
| ACL SRW 2026 Pareto ReAct | 累计 token 预算下的准确率曲线；边际成本指标 | 是；Reflexion 用金标提前停止使其成本被低估 | 3 个种子；N=500/500/1,015；逐实例 token 日志事后计算；Pareto | 离线 post-hoc；Reflexion 成本/准确率都偏乐观；无钱/缓存/工具费；仅 Gemini 2.5 Flash | [S4] |
| Prompt-Induced Waste (2026) | **端到端每成功任务成本**；token、cache、工具、推理时长、人工追踪 | 是；4,644 次有效 run；废弃分支/冗余验证 | 24 个确定性编码任务×6 模型+Sonnet 5；任务内配对、task-clustered bootstrap | 代码任务；无移动/文件；24 任务限制外推；“efficiency”受 prompt/harness 交互影响 | [S9] |
| Six Pitfalls (2026) | 网关记录的 billed cost：fresh/cache write/cache read/output；含缓存 | 是；8,520 计划 cells；丢失/失败 cell 有预注册排除 | 任务-聚类 bootstrap（B=200,000）；sign-flip；exact McNemar；Holm；counterbalanced re-run | 一个 harness 主对比；6 模型；两个套件；缓存 regime 与 provider 混淆；外部效度有限 | [S8] |
| Beyond Leaderboard Ranks (2026) | 重算 HAL 58,197 条 run-task 的标准化 token 成本；部署成本 cap | 是 | 58,197 records；7 基准；精确 McNemar+BH；预算选择策略 | 回溯数据、无新执行；解析依赖价格假设；策略在历史数据上开发 | [S7] |
| Cost-Accuracy Frontiers (2026) | 每任务成本轴；区分均值/中位数；前沿成员概率 | 是 | bootstrap 重采样单元；Hausdorff 置信带；split-sample 校正；SWE-bench/Terminal-Bench/τ²-Bench | 预印本；成本轴选择本身是建模选择；任务聚类/仓库聚类；小种子偏差 | [S19] |
| τ-bench (ICLR 2025) | 无成本主指标；pass^k 可靠性 | 是（多次试验） | 模拟用户+数据库终态校验；GPT-4o 整体<50%，retail pass^8<25% | 无成本、无重试预算、无真实文件副作用；pass^k 需可重置环境 | [S12] |
| AgentBench (ICLR 2024) | 无成本；按环境任务成功率 | 否 | 8 个交互环境；多个 API/开源 LLM；任务成功率 | 2026 综述将其列为无完整成本记录的基准之一；跨环境不能直接平均 | [S13][S10] |
| HELM (TMLR) | 模型级效率：去噪推理时间 + 训练 CO₂ 代理；准确率-效率 Pareto | 否 | 7 类指标（含 efficiency）；30 模型/42 场景；4,939 runs；API 约 $38,001、约 19,500 GPU 小时 | 不是 Agent 任务成本；无工具/重试/人工；训练 CO₂ 多为估算；推理时间受服务栈影响 | [S11] |
| Agent-as-a-Judge / PaperBench | 评委/评测成本：Agent-as-a-Judge 比人评省 97.64% 成本；PaperBench 单次 20 篇 rollout $8k、评分 $66/篇 | 否（评测侧） | 55 个 DevAI 任务；PaperBench 20 篇论文；人类专家基线 | 模型评委有偏差/噪声；PaperBench 长时程、成本高；人类基线耗时 | [S22][S23] |
| 移动端效率（AndroidWorld 类、BlinkAgent） | 移动端 tokens/task、步数、run time；设备侧内存/能耗/温度（BlinkAgent） | 部分 | AndroidWorld 运行报告 tokens/steps/time；BlinkAgent 实测 2.05s/step | 无官方逐任务电量榜单；云端模型与本地设备不同；GUI 为主，非本地文件交付 | [S26][S25] |

### 2.1 成本-准确率联合评估

- **AI Agents That Matter**：核心不是“报一个成本”，而是“在成本受控下比较”。它用 5 次 HumanEval 运行均值画准确率-成本 Pareto，发现 LATS 比 warming 基线贵 50 倍以上，而简单 retry/warming 基线可与复杂 Agent 持平；SWE-Agent 每任务封顶 $4，SWE-bench 整轮评测可能超过 $8,000；并指出多数 Agent 基准缺合适 holdout、社会成本/human-in-the-loop 未计入。[S1]
- 它区分**固定成本**（一次性优化/提示搜索）与**可变成本**（每次运行）；对下游采购，美元是真正关心的 construct；对模型研究，研究者可能用参数量/训练算力作可控代理。[S1]
- **HELM** 先做了“多指标而非单准确率”：用 efficiency 类别显式暴露 accuracy-efficiency trade-off，并指出效率在移动场景尤其重要。[S11]
- **Cost-of-Pass** 把准确率与成本压成一个经济学量：`v(m,p)=C_m(p)/R_m(p)`，并定义 `frontier cost-of-pass` 为所有模型或人类专家中的最小值；其人类基线用“所需专业、单位时间、工资”估计。论文报告：轻量模型在基础定量任务上最省，推理模型在复杂定量任务上最省；多数投票/自精炼的边际收益通常不足以覆盖成本。[S2]

### 2.2 预算受限/等预算对照

- **EMNLP 2026**：显式将在线技能/记忆/工作流模块的 token 开销计入；在固定总预算下，把多余预算给普通 actor 多走几步，往往与这些模块持平或更好；这说明“记忆/技能”不能自由外挂，评测要按同预算比较。[S3]
- **BCAS**：把剩余预算显式暴露给 Agent，并用它门控工具调用；在 6 个 LLM×3 个 QA 基准上，准确率随搜索次数增加到一个小上限，之后收益递减；混合检索+轻量 rerank 最稳。[S5]
- **ACL SRW 2026**：用逐实例 token 日志事后构造累计准确率-预算曲线；sampling 方法常多花 3–5 倍 token 换小提升；Reflexion 的 token 成本是**乐观下界**，因为它的重试用金标停止条件判断，真实部署没有这个标签；其准确率也同样乐观。[S4]
- **Two Thirds of the Best-of-K Oracle Band**：在 τ²-bench 上跑 n 次取最好，比单次高 2.19–22.37pp；但无奖励选择时，选得不好会从 −23.68 到 +12.28pp 不等。**任何“跑 n 次”的 Agent 都必须先弥补 n 倍调用成本。**[S30]
- **对 sujinn**：token 匹配只能作为中间控制；最终预算应同时是 token、钱、时间、最多重试次数的约束，否则“在 token 上打平”可能只是把成本挪到时间和失败上。

### 2.3 成本报告型基准/榜单

- **HAL**：用统一 harness 跨数百 VM 并行评测，21,730 rollouts/9 基准/9 模型，约 $40k；公开 2.5B token 日志。它证明“标准化成本记录”可行，但规模远超手机端。[S6]
- **HAL 重分析（Beyond Leaderboard Ranks）**：58,197 条 run-task 记录，7 个基准；27/35 个 accuracy-cost Pareto 步骤在统计上不可分辨；SWE-bench Verified Mini 上 40.1% 的成对比较在 BH 校正后仍不可分辨；48 个任务的最佳分辨率下限 12.5pp、80% 功效 20.7pp；**published 与重建成本之比 95 分位 5.00、最大 11.7 倍**；缓存 token 重复计数会造成假成本；难任务更贵（$4.38/cell vs 中档 $2.59），按难度过滤会系统性低估总成本。[S7]
- **SWE-bench**：2026 年官方榜单出现 `Avg. $`；Bash-only 结果统一用 mini-SWE-agent，500 实例。成本口径细节（是否含 VM/重试、是否按 instance 平均）未在静态页面核实。
- **Terminal-Bench**：榜单直接列 COST 与 TOKENS，并以 cost-vs-pass-rate Pareto 展示；Terminal-Bench 3.0 有 74 任务、7 领域；报告称 GPT-5.6 Sol 与 Fable 5 通过率接近，但前者便宜约 40%、token 少约 50%；其榜单给出 ±95% CI。[S15]
- **Claw-SWE-Bench**：350 个真实 GitHub issue、8 语言、43 仓，显式报告 cost/duration/tokens/turns/cache hit rate；强调同一模型下 harness 的资源消耗差异很大。[S16]
- **但注意**：这些榜单的成本主要是 LLM/API 账单，**没有看到把工具/VM/人工接入成本、设备能耗和验收评审合并成“全成本”的官方榜单**；2026 综述的 0/17 完整 cost record 是这一现实的直接证据。[S10]

### 2.4 HELM 的效率维度

- HELM 明确把 **efficiency** 作为七类指标之一（accuracy、calibration、robustness、fairness、bias、toxicity、efficiency），并在准确率-效率之间画 Pareto。[S11]
- 官方代码中的效率指标包含：**推理去噪运行时间（inference denoised runtime）** 与 **训练效率的 CO₂ 估计代理**（有报告值用报告值，否则从硬件/区域/训练时间估计）；不是按 Agent 任务计量美元，也不含工具/重试/人工。[S11]
- HELM 的评测本身也昂贵：v0.1.0 共 4,939 runs、约 122 亿 token、1,743 万次查询、商业 API 约 $38,001、开放模型约 19,500 GPU 小时。[S11]
- 对 sujinn：HELM 的“多指标+Pareto”思想可借用；但其效率指标不能替代任务成本，尤其手机本地模型的“美元/token”可能接近零，而时延、电量、热和用户等待才是成本。

### 2.5 τ-bench、AgentBench 与可靠性正交维度

- **τ-bench**：提出 pass^k（k 次独立试验全部成功的任务比例），用模拟用户和数据库终态验收，GPT-4o 整体<50%，retail pass^8<25%。pass^k 解决的是“稳定性/一致性”，不是成本；其试验需可复位环境。[S12]
- **AgentBench**：8 个交互环境的任务成功率；没有完整成本记录。2026 综述将其列为被检视的 17 个代表性基准之一，17 个都没有完整标准化 run-cost 记录。[S13][S10]
- **对 sujinn**：pass^k 可以与成本联用，但必须：
  1. 不把“成功 K 次”的 pass^K 与“至少一次成功”的 pass@K 混比；
  2. 每次 attempt 的成本、重置成本和外部副作用全部计入；
  3. 真实用户文件不可随意复位，因此手机产品的“重试”不是免费的独立采样。[S12]

### 2.6 LLM 评委、人类与评测成本

- **Agent-as-a-Judge**：在 55 个 DevAI 编码任务上，以 Agent 评审 Agent，声称相对人类专家节省 97.72% 时间、97.64% 成本，且与人类评估基线一样可靠。[S22]
- **PaperBench**：20 篇 ICML 论文复现，o1 IterativeAgent 12 小时 rollout 约 $400/篇，一轮 20 篇约 $8,000；o3-mini SimpleJudge 评分约 $66/篇；Code-Dev 版评分约 $10/篇。**评分成本本身可能相当于 actor 成本的约 16.5%。**[S23]
- **GDPval**：44 个职业、220 个公开任务；明确讨论“模型+人类监督”相对独立专家是否更便宜更快。[S24]
- **Cost-of-Pass** 把人类专家的“时间×工资”作为成本基线；AI Agents That Matter 则批评当前 Agent 评测普遍不考虑人类在环中的监督/确认成本。[S2][S1]
- **对 sujinn**：程序化验收优先；LLM 评委只做软质量，固定 rubric/prompt、至少两次重跑、抽 20% 人评；评委成本单列，绝不混入产品 CPS，也不让 actor 自评。

### 2.7 评测统计：方差、置信区间与成本前沿

- **Miller (2024)**：把评测当作实验，给出均值/差异的抽样公式与实验规划；强调“评测题目来自一个未观测的超总体”。[S20]
- **On Randomness in Agentic Evals**：60,000 条 SWE-bench Verified 轨迹显示，单次 pass@1 随选中的运行变化 2.2–6.0pp；temperature=0 的 run 标准差仍常 >1.5pp；pass@5 相对 pass@1 最多提升 24.9pp。**单次运行不能作为比较依据。**[S21]
- **Cost-Accuracy Frontiers**：把 Pareto 前沿当作“随机集合的估计”，提出按正确重采样单元做 bootstrap、用成员/支配概率替代二元标记、对前沿曲线做置信带、用 split-sample 校正选择偏差。实测：任务按仓库聚类后区间宽度 ×1.94；任务级重采样对“泛化到新仓库”的覆盖只有 0.654，而按仓库聚类为 0.927；榜单 105 个相邻排名中只有 9 个在 P≥0.9 下被支持。[S19]
- **Six Pitfalls**：给出可操作的测量协议——每个请求经网关记录 provider 的 usage/cache、与账单对账（一个 62-run 开发试跑误差 0.023%）、在每个 task×seed block 内随机 arm 顺序、按 task 做配对 bootstrap、用 sign-flip/McNemar+Holm；并提醒一个套件、一次运行、一个顺序都不够。[S8]
- **HAL 重分析**：小评测集不能解决 12.5–20.7pp 的差距；27/35 前沿步骤不可分辨；成本重算误差最高 11.7 倍。**成本比较的可信度首先取决于成本测量，而不是统计方法。**[S7]

## 3 学术方法对 sujinn 的可用部分

### 3.1 可直接采用

1. **把 cost-of-pass 作为“每成功任务成本”的理论锚点**：CPS 必须包含失败尝试和重试；报告 aggregate CPS（总成本/成功数）以及按任务的成功概率；R=0 的任务不要平均成无穷大，单列“零成功任务数”。[S2]
2. **固定预算 + 预算曲线**：报告 `success@B` 和 `{0.5B, 0.75B, B, 1.25B}` 的曲线；主结论看 B，次要结论看曲线，避免只在一个人为 cap 上碰巧赢。[S1][S3][S5]
3. **任务级统计**：任务为分析单元；每个任务 K 次运行；先聚到任务，再配对 bootstrap/置换检验；不要把 K×N 次 run 当独立样本。[S1][S7][S19]
4. **成本账本**：调用级记录 token/cache/成本/目的；工具、记忆、验收、人工、设备分开；价格快照固定；对账 provider 账单；随机化 arm 顺序。[S8]
5. **失败/重试全部入账**：所有失败 run 的成本进分子；预算耗尽算失败（除非已验收）；基础设施失败的排除规则预注册；ITT 报告。[S1][S8]
6. **Pareto 而非单点排名**：报告准确率-成本前沿时，给前沿成员概率/置信带，不把点估计当“支配”。[S1][S19]
7. **程序化验收 + 低权重 LLM 评委**：与 sujinn 现有 L1/L2/L3 验收一致；评委成本/噪声单列。[S2][S22]
8. **人类与评测成本显式化**：人类接管分钟、验收时间、LLM 评委成本、评测基础设施成本都要有字段；不要把“评测”当免费。[S1][S23]
9. **模型/harness 固定或显式交叉**：同一模型下换 harness 成本可差数倍；比较时应固定或做 factorial；报告 harness 版本与 rerun。[S17][S18]

### 3.2 需要改造

| 学术做法 | 直接搬到 sujinn 的问题 | 改造建议 |
|---|---|---|
| Cost-of-Pass 的 `C/R` | 假设每次尝试独立、单次成本恒定；真实设备缓存/记忆会让成本随历史变化；R=0 会无穷 | 用 aggregate CPS 作账本；per-task CoP 只作诊断，并报零成功任务；重试状态化时用实际轨迹成本 |
| 云端美元/token 预算 | 本地模型边际美元≈0；token 不是电量/时延；27 个任务的 R 估计不稳 | 预算做成向量（¥/token/时间/重试/电量），主检验选一个主预算，其他作 guardrail |
| 多试验 pass^k | 真实用户文件不可重置；外部副作用不可重复；用户不可能接受 8 次独立尝试 | 用受控沙箱/副本做评测；评测中的 pass^k 与产品重试语义分开；成本含重置/清理 |
| HAL/多基准大榜单 | 21,730 rollouts/数百 VM 远超手机评测预算；领域不匹配 | 采用其成本字段与统计流程，自建 30–50 个手机文件任务；不照搬规模和任务类型 |
| 只报 `cost per task` | 失败/重试被平均掉；与用户实际“交付”不对应 | 主报 CPS + success@B；`cost per task` 仅作诊断/预算规划 |
| LLM 评委作为主判据 | 成本、偏差、方差；长任务中评委成本可达 actor 的 16% | 程序化验收为主；评委仅软质量；抽检/κ/重跑；成本独立预算 |
| HELM 效率 | 模型级去噪时间/训练 CO₂，不是任务级；不含工具/重试/人工 | 只借“多指标 Pareto”思想；任务级另建成本账 |

### 3.3 不能照搬（对手机本地单主 Bot 尤其）

1. **纯云端美元成本 + 云模型榜单**：手机本地推理没有逐 token 账单；真正约束常是电量、热、后台存活、时延和用户等待。云端价格只能作“若用云模型”的替身估计。
2. **500 实例/350 实例/21,730 rollouts 的基准**：SWE-bench Verified 500、Claw-SWE-Bench 350、Terminal-Bench 2.1 约 89×5（[S31] 的第三方复现口径）、HAL 21,730；手机端评测成本、时间、存储、后台限制都不允许；且算力形态不同。
3. **Docker/VM/GPU/联网环境**：SWE-bench/Terminal-Bench/τ-bench 的容器、数据库重置、模拟用户与手机 App 的实际权限、文件系统、SAF、Doze/phantom 完全不同。
4. **τ-bench 式 pass^k**：需要可重置环境、模拟用户、独立多次采样；真实用户的票据/相册/合同时，一次写入就改变了任务，不能免费重置，还会产生隐私/回滚/重复副作用成本。
5. **只做 token-matched 的等预算**：token 相等不等于钱、时间、电量相等；本地缓存、OCR、检索的价格结构也不同；token 只能作中间控制。[S3][S8]
6. **发布成本直接横向比较**：不同论文/榜单的 agent loop、系统提示、缓存、重试、harness 都不同；同一模型换 harness 的 charged tokens per resolved task 可差 >20 倍，成本差 <10% 到 3–4 倍；不固定 harness 的比较没有意义。[S18][S17]
7. **HELM 的 efficiency 或 PaperBench 的 cost 直接当任务成本**：前者模型级，后者是长时程研究复现；均不含 sujinn 所需的人工、电量、外部工具和用户等待。
8. **WebArena/AndroidWorld/跨 App 代点任务**：市场/平台已经收缩；sujinn 的产品方向是本地文件到可验收交付物，不能把 GUI 代点任务当主集。
9. **“记忆/技能是免费外挂”**：EMNLP 2026 的 token 匹配对照、DejaVu 中 Mem0 记忆提取器 token 未计入，都说明必须把记忆构建/检索/维护/前缀破坏计入。[S3][S29]

## 4 建议的指标体系与公式

### 4.1 主指标：CPS@B + success@B，反对单指标

- **指标谱系**：① 每任务成本（均值/中位/P90/P99）；② 每成功任务成本/CPS/cost-of-pass；③ 固定预算成功率 `success@B`；④ 准确率-成本 Pareto 与前沿成员/支配概率；⑤ 单位成本产出的准确率（accuracy per $）；⑥ token/步数/调用数等成本代理；⑦ 墙钟时间、人工分钟、设备电量；⑧ 评测成本（judge/评测基础设施）——最后一项不进产品 CPS。[S1][S2][S3][S7][S19]
- **主经济指标（北极星）**：`CPS@B` = 在每任务预算 B 和固定重试策略下，**所有实际花费（含失败、重试、记忆摊销、工具）除以成功交付次数**（本节以成功 run 计；财务口径另报每不同成功任务数，见下）。它是“交付一个可验收任务多少钱”的直接回答，也是定价/毛利/回本点的基础。
- **主统计检验（实验决策）**：`success@B` = 每次运行“验收通过且总成本 ≤ B”的比例。它是 0/1 的任务级量，配对检验/区间更稳，不受成本分母抖动影响；适合 30–50 任务、K=8 的设计。
- **结论**：二者必须同表。**不建议只用 CPS**：CPS 是重尾比值，少数极端任务/成功数变化会大幅改变它；也不建议只用 success@B：B 是人为阈值，且不能直接告诉单位经济。若必须给管理层一个数字，用 CPS@B；但上线/换方案的依据必须同时看 success@B 不下降。
- **形式化锚点**：Cost-of-Pass 的 `C/R` 给出理论含义；但 sujinn 的任务中可能出现多个零成功任务，逐任务 `C/R=∞` 不宜直接求均值。用 aggregate CPS 和 per-task 成功概率；零成功任务单列。[S2]
- **分母要写清**：本节的 `CPS` 以“成功 run”为分母，是评测视角的每次成功尝试成本；若同一任务在 K 次中多次成功，财务上的“每个交付任务”应另报 `全部花费 / 至少一次成功的不同任务数`。两个数字都称“每成功任务成本”时会误导，报告必须注明分母。[S2]
- **可靠性**：`pass^K` 与 `pass@1` 同报，不能混用；K 固定，不因结果换 K。[S12]
- **移动端 guardrail**：P50/P90 时延、人工接管分钟/任务、设备能耗（mAh/Wh）/任务、热/节流事件、后台中断率。这些不是“软指标”，是手机产品真实成本。

### 4.2 成本账本：该含哪些项、常漏什么

| 类别 | 必须计入的项 | 常见遗漏 | 证据/原因 |
|---|---|---|---|
| 模型 | fresh input、cache read、cache write、output、隐藏 reasoning；每次调用按用途（plan/act/retrieve/extract/verify/judge） | **缓存写入/读取**；**隐藏推理 token**；重试/判断调用 | 不计缓存会反号；缓存断点可让矩阵便宜 3.4 倍；隐藏推理可占 87.1% 输出 token、78.4% 运营碳。[S8][S28] |
| 记忆 | 检索/embedding/rerank、抽取、写回、压缩、维护、注入；构建成本摊销 | **记忆抽取 token**、**维护/过期/冲突处理**、**缓存前缀破坏**、注入导致的额外步数 | DejaVu 中 Mem0 提取器 token 未计入；EMNLP 模块开销常不报。[S29][S3] |
| 工具/环境 | 搜索、OCR、文档转换、浏览器、VM/执行、存储、网络、API | 工具结果回灌 context 的成本；失败/超时工具调用；VM/存储费用 | Prompt-Induced 中工具层占运行成本约 4–12%。[S9] |
| 失败/重试 | 整任务重试、部分重试、超时、预算耗尽、取消；**被废弃的中间步骤** | 用金标/先验停止重试造成的乐观成本；只统计成功样本；丢弃失败 run | Reflexion 的成本是乐观下界；12.5% 计算在废弃步骤；SWE 类 19.5%。[S4][S27] |
| 人工 | 用户确认、接管分钟、等待、专家复核、返工 | 人工接管/确认；人类评委；等待；专家基线 | AI Agents That Matter 指多数评测未计 human-in-the-loop；Cost-of-Pass 纳入人类专家基线。[S1][S2] |
| 设备 | 电量/瓦时、电池循环、NPU/CPU、发热/节流、模型下载/存储、后台唤醒、冷启动 | **设备能耗**、热、后台约束、模型下载、用户等待 | 手机端无官方逐任务电量榜单；BlinkAgent 报告内存/能耗/温度；HELM 仅模型级 CO₂。[S25][S11] |
| 评测/验收 | LLM 评委、评委重跑、人类抽检、验收脚本、评测基础设施/VM、开发集调参 | 评委成本；人工校准；评测基础设施；开发集/选择偏差 | PaperBench 评分 $66/篇 vs rollout $400/篇；HAL 总评测 $40k。[S23][S6] |
| 外部性/财务 | 回滚/清理、重复副作用、退款/补偿、价格日期/汇率/缓存折扣 | 回滚/补偿；价格快照；缓存折扣；过期价格 | 缓存/价格/重试会使“报出的成本”与账单差数倍。[S7][S8] |

**总账公式（建议同时保留两种口径）**：

```text
C_run(i,k) = Σ_calls c_model + c_tools + c_memory + c_retry
             + c_human + c_energy + c_misc

CPS@B = (Σ_{i,k} C_run(i,k) + K_build + K_maint) / (Σ_{i,k} y(i,k))
         （y=验收通过=1；零成功时 CPS=∞；所有失败/重试均在分子）

CPS^marginal = (Σ_{i,k} C_run(i,k)) / (Σ y(i,k))
CPS^fully-loaded = (Σ_{i,k} C_run(i,k) + 摊销的构建/维护/Dev) / (Σ y(i,k))
```

- **边际口径**和**全摊口径**都报：前者用于产品真实增量，后者用于投资/定价；`K_build` 按预期复用次数 U（如 50/200/1000）摊销，报告回本点。
- **评测成本单独另算**：LLM 评委、人工抽检、评测基础设施不进产品 CPS，但必须在实验预算中单独列出，否则“省成本”的实验本身可能很贵。[S23]

### 4.3 30–50 个任务：统计上可信的做法

**设计**（与 deep-02 的 40+8 对齐）：

- 主集 40 个真实手机/文件任务（4–5 类，每类 8–10 个）+ 边界集 8 个；每个 arm 每任务 K=8 次（主集）。四臂则 `40×8×4=1,280` 次运行；50×8×4=1,600。
- 若只有 30 个任务，K=8 的独立 MDE 约 13pp；30×5 只能探索，不能宣称小效应。40×5 只能对 ≥14pp 下结论；要检 10pp 用 50×8。[S20]
- **统一预算 B**：由开发集的无记忆 P90×1.5 得到（或 = 产品预算上限）；同时设 token 上限、时间上限、设备电量上限、重试上限；四臂相同；触顶且未验收算失败。
- **配对**：同一任务在四臂之间配对；任务内、不同 arm 的执行顺序随机化并记录（counterbalanced）；报告顺序效应。[S8]
- **价格快照**：固定模型版本、日期、汇率、缓存折扣；用同一 price sheet 重算所有 run；如有网关，与 provider 账单对账。[S8]

**指标与公式**：

```text
对任务 i 的第 k 次运行：c_ik（元，含失败/重试/工具/记忆/人工/能源折算），
                         y_ik ∈ {0,1}（独立验收）
b_ik = 1[y_ik=1 且 c_ik ≤ B]

S@B = (1/nK) Σ_i Σ_k b_ik            # 固定预算成功率（主统计指标）
P_i = (1/K) Σ_k y_ik                 # 任务级成功率；任务为分析单元
CPS = (Σ_i Σ_k c_ik) / (Σ_i Σ_k y_ik) # 每成功任务全摊成本；零成功时∞
CoP_i = c_i / P_i  （c_i=(1/K)Σ_k c_ik；仅作诊断，零成功任务报∞；不要直接平均）
pass^K = (1/n) Σ_i 1[任务 i 的 K 次全部成功]
```

- 主检验：`B−C` 的 **任务级配对差**（每任务先算 K 次均值，再跨任务平均）；sign-flip permutation + task-cluster bootstrap 95% CI。[S1][S7][S20]
- CPS：**比值估计**（总成本/成功数）；按任务重采样（保留该任务全部 K 次），10,000–200,000 次 bootstrap；报告 95% CI；同时给 total、median、P50/P90/P99、最大单任务成本。均值成本在重尾难度下会误导，中位数在种子少时也有偏，二者都报。[S19]
- 若任务嵌套在类别/用户下：任务级为主；类别/用户层聚类仅在类别数足够时作敏感性；4–5 个类别不能支撑“泛化到新类别”的推断。SWE-bench 仓库聚类的例子说明聚类会显著放宽区间（×1.94）。[S19]
- 方差报告：run 间 CV、per-task 成本分布、pass^1 与 pass^K 的差、LLM 评委的重跑翻转率/κ、执行顺序效应；不要只报一个 seed 或一个均值。[S21][S8]
- 评委：程序化验收优先；LLM 评委同 rubric/prompt、至少两次、20% 人评；评委成本另列；actor 不能自评。[S22]
- 选择偏差：不要用同一批数据先选最优 arm 再报其“显著”；预注册或留出；报告前沿时给成员概率/置信带。[S19]
- **样本量公式**（80% 功效、双侧 α=.05；p=0.5 的独立近似）：`n ≈ 3.92/(K·δ²)`；配对任务级用 `n ≈ 7.85·s_d²/δ²`，`s_d` 为任务级配对差的标准差；以 pilot 重算。下表是独立假设下的 MDE（pp）：[S20]

| K \ 任务数 n | 30 | 40 | 50 |
|---|---:|---:|---:|
| 5 | 16.2 | 14.0 | 12.5 |
| 8 | 12.8 | 11.1 | 9.9 |
| 10 | 11.4 | 9.9 | 8.9 |

- 评测本身也是成本：40×8×4 约 1,280 次运行；若每次运行平均 ¥1–2、再加评委/人评，先做 pilot 估总预算；HAL/PaperBench 的经验说明评测可能比模型调用贵。[S6][S23]
- 停止规则：预注册，不做期中“看起来赢了”就停；基础设施失败的排除规则先写死；失败样本全部保留；新增任务算新实验。[S1][S20]

### 4.4 建议报告格式

```text
请 求：sujinn 任务成本评测（日期、模型快照、harness 版本、price sheet、B、重试策略、设备）
任务集：主集 n=__（类别__），边界集 n=__；排除/缺失 run 数=__；随机化/顺序平衡说明
主对比：A vs C（预注册）
主表：
  Arm | runs | K | S@B (95% CI) | CPS (95% CI) | mean/P50/P90 cost | pass^K | human min/task | kWh/task | cache hit
  A   | ...  | 8 | ...           | ...           | ...               | ...     | ...            | ...       | ...
  B   | ...
  C   | ...
成对差：S@B +__pp [95% CI]，置换 p=__；CPS ratio __ [95% CI]；零成功任务数=__；MDE=__pp
预算曲线：S@0.5B / S@0.75B / S@B / S@1.25B；pilot 方差与功效
成本账：模型____% / 工具____% / 重试____% / 记忆____% / 人工____% / 设备____% / 评测____%
失败分类：输入缺失/解析/校验/工具/认证/预算耗尽；各类总花费与平均花费
评测成本：actor + judge + 人工抽检 + 基础设施；与产品 CPS 分开
局限：任务数、K、零成功、价格日期、缓存/顺序、评委噪声、外推范围
```

### 4.5 手机本地单主 Bot 的额外口径

- **成本向量**：云端/工具 ¥、token、墙钟时间、设备电量（mAh 或 Wh）、热/节流、人工分钟、存储/下载。不要把它们压成一个隐含权重的“总分”；除非明确说明电价/人工时薪/各项权重。
- **设备能耗**：在目标机上按任务测；记录屏幕/网络/NPU/CPU、后台时间、唤醒锁、充电状态；报告 Wh/任务与 P90；至少旗舰+中端各一台。[S25]
- **用户时间**：等待、确认、接管、返工；以“每成功任务人工分钟”与“每任务等待分钟”报告；不能因为“用户不在付费”就省略。
- **预算 B**：建议以“每任务可接受资源包”定义（如 ¥X、tokens≤T、wall≤W、重试≤r、电量≤E）；主检验选钱/时间之一，其他作 guardrail；若用云模型，钱有意义；若全本地，时间/电量和人工才是主约束。
- **评测沙箱**：真实文件需副本和重置；外部副作用（发送、下单、删除）必须隔离/禁止；评测的重置/清理/回滚成本进上方成本账的“评测/外部性”项。[S1][S12]

## 5 未验证/风险

- **未做实验**：本文所有“对 sujinn 的建议”是对外部证据的外推，未在手机文件任务上验证；本地模型的价格/能耗/时延、缓存命中、重试行为和后台限制都可能改变结论。
- **SWE-bench 成本口径未核实**：官方动态榜单的 `Avg. $` 是否含 VM/重试、是否按 500 实例平均，静态抓取未确认；不要把其数字与自建账本直接相加或比较。[S14]
- **Terminal-Bench 成本口径未核实**：官方页面未能确认 `COST` 是总评测成本还是每任务成本；3.0 的 cost/Token 例子来自新闻页。[S15]
- **HELM**：效率指标为模型级去噪运行时间与训练 CO₂ 代理，不是 Agent 任务成本；具体指标实现来自官方代码和二手综述，原论文 §4.9 的完整定义未逐字核对。[S11]
- **2026 预印本**：Six Pitfalls、Beyond Leaderboard Ranks、Cost-Accuracy Frontiers、Prompt-Induced Waste、Claw-SWE-Bench、BlinkAgent 等未全部同行评审；结论可能被进一步修正。
- **综述样本**：Nageshwaran et al. 的 0/17 来自系统性综述的 17 个代表性基准，不是全部；Springer 全文访问受阻，个别数字来自摘要/检索片段。[S10]
- **成本测量本身的局限**：价格快照、缓存折扣、执行顺序、代理/网关变体、缺失 usage 字段都可能制造数倍差异；“精确数字”可能只是精确的错误。[S8][S7]
- **小样本统计**：30–50 任务无法验证 5pp 以下效应；多臂/多层聚类/评委噪声会进一步降功效；MDE 是近似，需 pilot 的 `s_d` 重算。[S20][S7]
- **移动端能量**：没有找到覆盖“本地文件 Agent 任务 + 人工 + 电量”的官方基准；BlinkAgent 是 GUI/模型推理层的设备测量，不能直接外推到文件任务。[S25]
- **人类成本口径**：Cost-of-Pass 的人类专家成本是估计值（工资×时间）；sujinn 用户接管时薪、返工成本、等待价值需本地测量。[S2]
- **LLM 评委**：即使比人评便宜，仍有偏差/重跑抖动，且评委成本可能占评测显著比例；不能让它成为唯一成功判据。[S22][S23]

## 6 来源清单

- [S1] Kapoor et al. **AI Agents That Matter.** arXiv:2407.01502, 2024（TMLR 2025）。https://arxiv.org/abs/2407.01502
- [S2] Erol, El, Suzgun, Yuksekgonul, Zou. **Cost-of-Pass: An Economic Framework for Evaluating Language Models.** ICLR 2026；arXiv:2504.13359. https://arxiv.org/abs/2504.13359
- [S3] Hajimiri et al. **Are Online Skill and Memory Modules Always Worth Their Tokens? A Budget-Constrained Study of Web Agents.** EMNLP 2026. https://aclanthology.org/2026.emnlp-main.1657/
- [S4] Simhadri. **What Moves the Pareto Frontier in Tool-Using Agents? A Compute-Aware Study of ReAct Variants.** ACL 2026 SRW. https://aclanthology.org/2026.acl-srw.82/
- [S5] **Quantifying the Accuracy and Cost Impact of Design Decisions in Budget-Constrained Agentic LLM Search.** LREC 2026. https://aclanthology.org/2026.lrec-1.808/
- [S6] Kapoor et al. **Holistic Agent Leaderboard: The Missing Infrastructure for AI Agent Evaluation.** arXiv:2510.11977；ICLR 2026. https://arxiv.org/abs/2510.11977
- [S7] Srinivasan, Menzies. **Beyond Leaderboard Ranks: Selecting Software Engineering Agents Under Budget Constraints.** arXiv:2611.21515, 2026-11-16. https://arxiv.org/abs/2611.21515
- [S8] Reischl, Feurer. **Six Pitfalls in Measuring the Cost of Coding Agents: Evidence from a Cross-provider Study of Code Mode.** arXiv:2612.15434, 2026-12-09. https://arxiv.org/abs/2612.15434
- [S9] Weinberger, Hozez. **Prompt-Induced Waste in Coding Agents: Reasoning, Effort, Harness Design, and End-to-End Cost.** arXiv:2608.01347, 2026-08-24. https://arxiv.org/abs/2608.01347
- [S10] Nageshwaran et al. **Large language model agent evaluation and benchmarking: a systematic survey, meta-taxonomy, and critical research roadmap.** Artificial Intelligence Review, 2026. https://doi.org/10.1007/s10462-026-11678-4
- [S11] Liang et al. **Holistic Evaluation of Language Models (HELM).** arXiv:2211.09110；TMLR. https://arxiv.org/abs/2211.09110 ；效率实现：https://github.com/stanford-crfm/helm/blob/main/src/helm/benchmark/metrics/efficiency_metrics.py
- [S12] Yao, Shinn, Razavi, Narasimhan. **τ-bench: A Benchmark for Tool-Agent-User Interaction in Real-World Domains.** arXiv:2406.12045；ICLR 2025. https://arxiv.org/abs/2406.12045
- [S13] Liu et al. **AgentBench: Evaluating LLMs as Agents.** arXiv:2308.03688；ICLR 2024. https://arxiv.org/abs/2308.03688
- [S14] **SWE-bench Verified official leaderboard.** https://www.swebench.com/verified.html（2026-12-28 访问）
- [S15] **Terminal-Bench official leaderboard** 与 **Terminal-Bench 3.0**（2026-07-30）。https://www.tbench.ai/；https://www.tbench.ai/news/terminal-bench-3-0
- [S16] Zheng et al. **Claw-SWE-Bench: A Benchmark for Evaluating OpenClaw-style Agent Harnesses on Coding Tasks.** arXiv:2606.12344. https://arxiv.org/abs/2606.12344
- [S17] Liu, Han. **What Does a Harness Buy? Tokens, Mostly.** arXiv:2610.04433. https://arxiv.org/abs/2610.04433
- [S18] Zhao, Poskitt, Lo. **Pairing Matters: Performance, Failures, and Efficiency in Lightweight Coding Agents.** arXiv:2610.32131. https://arxiv.org/abs/2610.32131
- [S19] Mashetty. **Cost-Accuracy Frontiers for LLM Agents Are Estimated, Not Observed.** Zenodo, 2026-10-26. https://zenodo.org/records/23669069
- [S20] Miller. **Adding Error Bars to Evals: A Statistical Approach to Language Model Evaluations.** arXiv:2411.00640. https://arxiv.org/abs/2411.00640
- [S21] Bjarnason, Silva, Monperrus. **On Randomness in Agentic Evals.** arXiv:2602.07150. https://arxiv.org/abs/2602.07150
- [S22] Zhuge et al. **Agent-as-a-Judge: Evaluate Agents with Agents.** arXiv:2410.10934；ICML 2025. https://arxiv.org/abs/2410.10934
- [S23] Starace et al. **PaperBench: Evaluating AI’s Ability to Replicate AI Research.** OpenAI, 2025. https://cdn.openai.com/papers/22265bac-3191-44e5-b057-7aaacd8e90cd/paperbench.pdf
- [S24] Patwardhan et al. **GDPval: Evaluating AI Model Performance on Real-World Economically Valuable Tasks.** arXiv:2510.04374. https://arxiv.org/abs/2510.04374
- [S25] Choi et al. **BlinkAgent: Rethinking On-Device VLM Inference for Low-Latency Mobile GUI Agents.** arXiv:2612.26032. https://arxiv.org/abs/2612.26032
- [S26] Yu et al. **Latent World Action Model for GUI Agents.** arXiv:2610.14228. https://arxiv.org/abs/2610.14228
- [S27] Pasandi, Arabzadeh, Pan. **Short: Plan as the Unit of Accounting in Agentic AI.** PACMI '26, 2026. https://dl.acm.org/doi/abs/10.1145/3843967.3844679
- [S28] Pasandi, Nadeem. **The Reasoning Tax: Profiling Test-Time Compute Carbon in Agentic AI Workloads.** ACM SIGENERGY Energy Informatics Review, 2026. https://energy.acm.org/eir/the-reasoning-tax-profiling-test-time-compute-carbon-in-agentic-ai-workloads/
- [S29] Fan, Gronskiy, Vasseur, Nushi. **DejaVuBench: Do Agents Learn from Experience over Ultra-Long Horizons?** arXiv:2612.10884. https://arxiv.org/abs/2612.10884
- [S30] Srinivas Harish. **Two Thirds of the Best-of-K Oracle Band in Tool Agents Is Unreachable by Reward-Free Selection.** ACL REALM 2026. https://aclanthology.org/2026.realm-1.39/
- [S31] **Terminal-Bench 2.1 methodology**（第三方复现文档，fast-agent；记录 89 任务×5 次、按任务聚类 ±1 SE 与计费方法）。https://github.com/evalstate/fast-agent/blob/d30717484947d03e12d8466b846da8407f3eb37c/docs/docs/benchmarks/methodology/terminal-bench-2-1/index.md

> 说明：本报告是只读文献调研，未改 sujinn 代码、未提交 commit、未在 sujinn 上运行实验。引用数字均来自上述页面；2026 年 arXiv 预印本与动态榜单需在决策前复核。
