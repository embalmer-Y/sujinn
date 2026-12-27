# 深度调研 01：经验复用的正向证据（2024–2026）

> 日期：2026-12-27（Asia/Shanghai）。只读调研，未修改 sujinn 代码。
> 前置：[bot-memory-task.md](bot-memory-task.md)（市场、手机智能体现状、无预算对照的反证、设计初稿）。
> 本稿的问题：经验以什么形态存、在什么条件下真的提高成功率并降低成本？按单位成本收益排序，手机端单 Bot 最适合哪一种？
> 方法：20+ 次 web_search / web_fetch，覆盖 arXiv、ACL Anthology、NeurIPS/ICLR 官方页与第三方核对材料；优先读原文 HTML 表格，读不到原文的数字标为“未能核实”。不自行复现实验。

## 0 结论速览

1. **经验复用对成功率有正向证据，但支持的是“主要目的”，不是“唯一目的”。** 同一套外部记忆还承载用户偏好、任务状态等；多数研究只测试了“任务经验”这一块。正向效应强依赖任务重复度、基线与模型，幅度从近零到相对 +50% 不等。**（证据强度：中）**
2. **形态决定成败：抽象、可核对的执行经验 > 原始轨迹/对话。** REM 把 105K token 原始轨迹压成约 270 token 的阶段化文档，才出现成本下降；原始/摘要形式在 oracle 检索下也不提高解决率。Hu et al. 的连续任务实验方向一致：ALFWorld A→B 上 raw 轨迹的 FWT 为 −9.5，abstract insight 为 +6.5，困难子集上 raw 的 ΔNL 低至 −26.1。**（证据强度：强，方向一致，但含未同行评审工作）**
3. **拆解/工作流复用是目前证据最完整的“降本”路线。** AWM 在 WebArena 上成功率 23.5→35.5（+51.1% 相对）、步数 7.9→5.9；计划模板缓存（APC）称平均成本 −50.31%、延迟 −27.28% 且性能保持；MetaFlowLLM/WISE-Flow 把 MetaFlow/带前置条件的工作流用于 AppWorld、WorkBench、ToolSandbox、τ²-bench。**（证据强度：中）**
4. **没有“免费的记忆”：绝大多数工作要额外推理，且很少做等预算对照。** 明确做了 token 匹配对照的 EMNLP 2026 研究发现：同样总预算下，普通基线“多走几步”在总成功率上打平或超过 AWM、ASI、ReasoningBank。只有 REM、Evolver、APC、ACE 等同时报告成本或延迟下降；REM 的成功率提升不显著（p=0.22），Evolver 是选择性诊断集，提取成本未计入。**（证据强度：强）**
5. **失败经验有增量价值，但必须被验证和治理。** ReasoningBank 在 WebArena-Shopping 上由“只存成功”42.2% 提到“成功+失败”46.5%；WISE-Flow 用成功/恢复成功/失败日志做对比归纳；Evolver 有 AntiGene，Strategy Genes 发现“紧凑警告”优于堆叠长失败史。反例是：失败教训可能是不成立的归因，会污染后续任务。**（证据强度：中）**
6. **“什么时候注入、留多久”与“存什么”同等重要。** REM 在任务开始注入约 270 token 的阶段文档，昂贵的实现记录只到校验失败才注入、一次后移除；raw oracle transcript 把成本从 452K 抬到 768K 且成功率不变。**（证据强度：中）**
7. **手机端直接证据很薄。** Mobile-Agent-E 的长记忆（Tips + 可执行 Shortcuts）带来 +6.5pp 的自进化增益、总体比此前 SOTA 高 22.1pp，但它是多 Agent 框架、作者自建基准，且未报告 token/成本。其他工作几乎都在 Web/桌面/企业 API 环境。**（证据强度：中）**
8. **对手机端单 Bot 的排序判断：最优是“200–500 token 的阶段化任务剧本 + 失败防坑清单 + 验收检查”，计划模板可缓存、可轻量适配；可执行 Shortcut 只作为可选插件。** 不建议把 2,500 token 文档型技能包、完整案例库或原始轨迹作为常驻上下文。**（证据强度：中，属综合判断而非某篇论文的直接测量）**

## 1 范围与方法

- 范围：2024–2026 的技能库、工作流记忆、策略/洞察记忆、失败经验、自我进化 Agent。按要求补核 2023 年的 Voyager/ExpeL/Synapse（它们仍是后续工作的基线）。
- 必核项：MetaFlowLLM、Evolver、REM、Memento、Synapse、AWM、ReasoningBank、ExpeL、Voyager；补充查到：Strategy Genes（EvoMap）、ACE、APC、Mobile-Agent-E、WISE-Flow、SkillWeaver、Agent KB、Hu et al. 的连续任务反证、EMNLP 2026 固定预算对照。
- 每项按同一组问题核对：记忆形态；基准/基线/模型；成功率变化；步数/token/成本；是否同预算对照；能否迁移；是否依赖额外推理。
- 数字优先级：论文 HTML 表格 > 论文摘要 > 会议官方页 > 第三方核对笔记/媒体。二手数字会在表中注明，并在正文提示未取得原始表格。
- 本文中的“提升”若未注明，是论文的原始表述；MetaFlowLLM、ACE 等未在摘要中说明是绝对百分点还是相对百分比，不能直接横向比较。
- 同名消歧：本稿 Memento 指 [2508.16153](https://arxiv.org/abs/2508.16153)（案例库 + 深度研究，非微调 LLM）；另一篇 2611.00244 的长上下文压缩 MEMENTO 不是跨任务经验复用，未纳入。REM 指 [2610.27377](https://arxiv.org/abs/2610.27377)（Reusable Experience Memory，编码 Agent），不是“反思记忆”的缩写。
- 未做：代码改动、基准复现、手机真机任务试验。所有“对 sujinn 的含义”都是外推，需要第 4.6 节的本地实验验证。

## 2 关键事实与数据

### 2.1 逐项核对表

| 工作（年份） | 记忆形态 | 基准 / 基线 / 模型 | 成功率 | 步数 / token / 成本 | 同预算对照 | 迁移 | 额外推理 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Voyager（2023） | 可执行代码技能库，按技能描述检索 | Minecraft 开放世界；此前 SOTA；GPT-4 | 无标准 SR：3.3× 独特物品、2.3× 移动距离、15.3× 科技树更快 | 未报 token/成本；多轮 GPT-4 迭代 | 未做 | 技能库可搬到新世界 | 课程生成、代码生成、执行反馈、自验证 |
| ExpeL（AAAI-24） | 自然语言 insights（ADD/EDIT/UPVOTE/DOWNVOTE）+ top-k 成功轨迹 | HotpotQA、ALFWorld、WebShop、FEVER；Act/ReAct/Reflexion；GPT-3.5 执行 + GPT-4 提炼 | HotpotQA 39.0±1.7、ALFWorld 59.0±0.3（综合）；FEVER 迁移 70.0 vs ReAct 63.0 | 未报 token；经验收集用 Reflexion 多次重试 | 未做 | 跨域 HotpotQA→FEVER 有正迁移 | 是：重试反思 + GPT-4 洞察抽取 |
| Synapse（ICLR 2024） | 完整成功轨迹作为 exemplar，向量记忆检索 + 状态抽象 | MiniWoB++、Mind2Web；RCI / MindAct；GPT-3.5-turbo、CodeLlama-7B | MiniWoB++ 99.2%（+10% 相对，64 任务/48 任务示范）；Mind2Web Step SR +56% 相对 | 未报 token；每步状态抽象调用 + 长轨迹 exemplars 占上下文 | 未做 | 跨任务/网站/域有测试，跨域绝对 SR 很低 | 是：每步 LLM 状态抽象 + embedding 检索 |
| AWM（2024） | 诱导的可复用 workflow（描述 + 状态/推理/动作步骤，实体做占位符） | WebArena、Mind2Web；BrowserGym 23.5；GPT-4-0613 | WebArena 23.5→35.5（+12.0pp，+51.1% 相对）；Mind2Web 步成功率 +24.6% 相对 | WebArena 步数 7.9→5.9；未报 token；在线归纳另有 LM 评审 | 未做 | 跨模板、跨网站、跨域有效（+8.9–14.0 绝对点） | 是：离线/在线 LM 归纳；记忆随积累增长 |
| MetaFlowLLM（NeurIPS 2025） | 分层经验树；每个节点是 MetaFlow：静态执行 workflow + 动态子任务 | AppWorld、WorkBench；ReAct/Reflexion；Qwen2.5-7B/32B、GPT-4o-mini/4o | AppWorld +32.3%、WorkBench +6.2%（原文口径）；WorkBench 准确率 +6.16%、副作用 −4.13% | 论文称降低执行成本，未给具体 token 数 | 未做 | 仅“相似历史任务”的节点复用，未证明新任务迁移 | 是：先用 RL 训练 MetaFlowGen，再做树检索 |
| Memento（2025） | 案例库：每个案例含问题/计划/成功失败标签；规划器检索案例后拆解 | GAIA、DeepResearcher；GPT-4.1 规划器 + o3/o4-mini 执行器 | GAIA 验证 87.88% Pass@3、测试 79.40%；OOD 案例记忆 +4.7–9.6pp | 未报 token/成本；规划器-执行器两段调用 + 案例选择 | arXiv 版未见；扩展稿称有，未能核实 | OOD 任务有正迁移（具体数据集未在摘要列） | 是：双角色 LLM + 学到的神经案例选择策略 |
| ReasoningBank（ICLR 2026） | title/description/content 结构化策略；成功与失败的 LLM-as-a-Judge 轨迹都提炼 | WebArena、Mind2Web、SWE-bench Verified；No Memory / Synapse / AWM；Gemini-2.5、Claude-3.7 | WebArena 40.5→48.8（+8.3pp，约 +20% 相对）；步数 9.7→8.3；失败经验使 Shopping 42.2→46.5 | 论文称最高减少 16% 步数；提取/检索有额外调用；MaTTS 用 k=5 额外采样 | 未做 | Mind2Web 跨任务/网站/域有提升 | 是：裁判、抽取、embedding 检索；MaTTS 额外计算 |
| REM（2026） | 阶段化文档（localize/understand/fix/verify，约 270 token）+ 按需实现记录（12K 字符，一次后逐出） | SWE-ContextBench Lite 99 任务；No memory / 各类记忆系统；Claude Sonnet 4.5 | 24.9→27.6（+2.7pp，p=0.22）；match@1 68.7% vs 最强 55.6% | 成本 −17%（452K→374K/task）、回合 −6、墙钟 11.9→8.8 分钟 | 未做（有成本下降，无“同预算多走步”对照） | 单次新任务复用固定历史池；未做真正长期迁移 | 是：轨迹抽取 1 次 + 每任务 rerank 1 次 + 环内 gate |
| Evolver（2026） | Gene（摘要/步骤/适用条件/匹配信号/验证计划）+ Capsule 案例 + AntiGene 负向经验；隔离与审核 | Terminal-Bench 2.1、SWE-bench Multilingual、SWE-rebench、GAIA；Claude Code/Codex；deepseek-v4.1-flash、gpt-5.6-sol | 83.13→87.50（+4.38pp，320 对诊断集）；9/16 配置提升、7 不变 | token −24.24%（1,641.1K→1,243.3K）；双成功对 −17.57%；注入预算 12KB | 未做；且明确不计经验提取等外部开销 | 明确未测；选经验时优先“同一任务”的旧轨迹 | 是：可选 LLM 蒸馏、检索、审核；无基座微调 |
| Strategy Genes（2026，厂商 beta） | 约 230 token 的紧凑 Gene：匹配信号/摘要/步骤/失败 AVOID/可选约束与验证 | 45 个科学编程场景；Gemini 3.1 Pro/Flash；4,590 次试验 | Gene 54.0% vs 无指导 51.0%（+3.0pp）；文档型 Skill 49.9%（−1.1pp） | Gene ≈230 vs Skill ≈2,500 token；未报任务侧 token 成本 | 是：与预算匹配的 Skill 片段对照，Gene 仍胜出 | 未验证（单领域） | 经验编写/进化流程存在但未量化 |
| ACE（ICLR 2026） | 演进式“playbook”：带唯一 ID、有用/有害计数的 bullets，增量 delta 更新，避免整篇重写 | agent 与金融基准；AppWorld 榜；未列出全部模型 | +10.6%（agent）、+8.6%（金融）；AppWorld 总均分匹配头部生产 Agent | 称显著减少适应延迟与 rollout 成本；摘要未给每任务 token | 未做（摘要未见等预算） | 多基准；跨任务迁移细节未看到 | 是：generator/reflector/curator，离线与在线更新 |
| APC（NeurIPS 2025） | 从计划阶段抽取并存储的结构化 plan template；关键词匹配 + 轻量模型适配 | 多个真实 agent 应用；摘要未列模型与基准 | 平均成本 −50.31%、延迟 −27.28%，性能保持 | 成本数字来自摘要平均；未列每应用明细 | 未做等预算多步对照 | 语义相似任务间复用 | 是：模板抽取 + 轻量适配模型 |
| Mobile-Agent-E（2025） | 长期 Tips（经验教训）+ Shortcuts（带前置条件的可执行原子操作序列） | Mobile-Eval-E；三个 LMM backbone；自建基准 | 比此前 SOTA 平均 +22.1pp 绝对；自进化模块 +6.5pp 绝对 | Shortcut 降低计算开销；未报 token/成本 | 未做 | 同一 benchmark 任务流；未证明跨 app | 是：每任务后经验反思；Manager/Operator 等 5 个 Agent |
| WISE-Flow（AACL Findings 2026） | 任务里程碑 + 带显式前置条件的动作块；从完整服务日志做对比归纳 | ToolSandbox 76 任务、τ²-bench 114 任务；Claude 3.7、Qwen3-235B-A22B | 至少 +3% Fβ（论文口径）且成功率最高 | 未报 token | 未做 | 同环境；附录称跨任务，本次未核 | 是：离线 3 轮归纳 + 检索/进度对齐/可行性检查 |
| SkillWeaver（2025） | 自主合成、可复用的网站 API 技能库 | WebArena 与真实网站；相对此前 agent | 相对成功率 +31.8%（WebArena）、+39.8%（真实网站）；跨 agent 迁移最高 +54.3% | 未报 token；探索/练习成本未计 | 未做 | 强 agent 的 API 可给弱 agent 用 | 是：探索、练习、技能精炼 |
| Agent KB（2025） | 跨框架经验知识库：轨迹聚合，混合检索（planning seeds + 反馈诊断） | smolagents、OpenHands；GAIA/HLE/GPQA/SWE-bench | smolagents 最高 +18.7pp（pass@3，基线为 pass@1 口径）；OpenHands 24.3→28.3 SWE-bench pass@1 | 未报 token | 未做 | 跨框架迁移 | 是：检索 + 反馈修复 + 分歧 gate |

> 表注：ExpeL 的 39.0/59.0 来自第三方核对笔记（原表未亲自取到）；FEVER 70/63/58 来自二手批判性综述，均按二手处理。MetaFlowLLM/ACE 的“+32.3%/+10.6%”是论文原始表述，绝对/相对口径不明；MetaFlowLLM 的 WorkBench 准确率 +6.16%、副作用 −4.13% 来自论文正文检索片段，未从会议原页直接复核。Agent KB 的 smolagents 是 pass@3 对基线 pass@1 的“up to”口径，不可直接等同。Synapse 99.2% 的任务覆盖（64/48）与 RCI（54 任务）不同，非严格同集对比。FWT=前向迁移（后续任务相对无记忆的成功变化）；ΔNL=困难子集上的新增学习率变化。

### 2.2 关键数字台账（结论 | 数字 | 来源与日期 | 一手/二手）

| 结论 | 数字 | 来源与日期 | 一手/二手 |
| --- | --- | --- | --- |
| AWM 在 WebArena 提升成功率并减少步数 | 23.5→35.5（+51.1% 相对）；步数 7.9→5.9 | [arXiv:2409.07429](https://arxiv.org/abs/2409.07429)，2024-09-11 | 一手 |
| AWM 跨模板/网站/域仍高于基线 | +8.9 至 +14.0 绝对点 | 同上 | 一手 |
| Synapse 在 MiniWoB++ 达近上限 | 99.2%（64 任务，仅 48 任务示范） | [arXiv:2306.07863](https://arxiv.org/abs/2306.07863)，ICLR 2024 | 一手 |
| Synapse 在 Mind2Web 相对提升 | 平均 Step SR +56%（GPT-3.5）；CodeLlama-7B 为 2.5× | 同上 | 一手 |
| ExpeL 综合成功率 | HotpotQA 39.0±1.7、ALFWorld 59.0±0.3 | AAAI-24；第三方核对笔记，2026-09-18 | 二手 |
| ExpeL 跨域迁移 | FEVER 70.0 vs ReAct 63.0 / Act 58.0 | arXiv:2308.10144；二手综述转引 | 二手 |
| ReasoningBank WebArena | 40.5→48.8；步数 9.7→8.3 | [arXiv:2509.25140](https://arxiv.org/abs/2509.25140) v2，2026-03-16 | 一手 |
| 失败经验对 ReasoningBank 的增量 | WebArena-Shopping：42.2→46.5 | 同上，Fig.7 | 一手 |
| REM 解决率与成本 | 24.9→27.6（p=0.22）；成本 −17%（452K→374K/task） | [arXiv:2610.27377](https://arxiv.org/abs/2610.27377)，2026-10-19 | 一手 |
| REM 原始轨迹虽 oracle 也无用 | raw oracle 成本 452K→768K，解决率不升 | 同上 | 一手 |
| Evolver 成功率与 token | 83.13→87.50；token −24.24%（选择性 320 对） | [arXiv:2611.07595](https://arxiv.org/abs/2611.07595)，2026-11-05 | 一手（厂商） |
| Gene 与文档型 Skill 的形态差 | Gene +3.0pp、Skill −1.1pp；≈230 vs ≈2,500 token | [arXiv:2604.15097](https://arxiv.org/abs/2604.15097) v4，2026-09-17 | 一手（厂商 beta） |
| Memento GAIA 与 OOD | 87.88% Pass@3（验证）、79.40%（测试）；OOD +4.7–9.6pp | [arXiv:2508.16153](https://arxiv.org/abs/2508.16153)，2025-08-22 | 一手 |
| 计划模板缓存降本 | 平均成本 −50.31%、延迟 −27.28%，性能保持 | [arXiv:2506.14852](https://arxiv.org/abs/2506.14852) v2，NeurIPS 2025 | 一手（摘要） |
| ACE 的 context 演进收益 | agent +10.6%、金融 +8.6% | [arXiv:2510.04618](https://arxiv.org/abs/2510.04618) v3，ICLR 2026 | 一手（摘要） |
| Mobile-Agent-E 的手机端收益 | 比此前 SOTA +22.1pp；自进化 +6.5pp | [arXiv:2501.11733](https://arxiv.org/abs/2501.11733)，2025-01-20 | 一手 |
| SkillWeaver 技能库收益 | 相对 SR +31.8%/+39.8%；跨 agent 迁移 +54.3% | [arXiv:2504.07079](https://arxiv.org/abs/2504.07079)，2025-04-09 | 一手（摘要） |
| 固定总预算下记忆的“牙膏效应” | token 匹配 vanilla 打平或超过 AWM/ASI/RB | [ACL 2026.emnlp-main.1657](https://aclanthology.org/2026.emnlp-main.1657/)，2026-10 | 一手 |
| 原始轨迹在连续任务中负迁移 | ALFWorld A→B：raw FWT −9.5 vs insight +6.5 | [arXiv:2604.27003](https://arxiv.org/abs/2604.27003)，2026-04-29（working paper） | 一手（预印本） |
| 负迁移集中在困难样本 | raw ΔNL −26.1 vs insight +3.3 | 同上 | 一手 |
| MetaFlowLLM 成功率 | AppWorld +32.3%、WorkBench +6.2% | [NeurIPS 2025 论文页](https://proceedings.neurips.cc/paper_files/paper/2025/hash/5c882988ce5fac487974ee4f415b96a9-Abstract-Conference.html) | 一手（摘要） |
| WISE-Flow 的 τ²-bench 增益 | Fβ 至少 +3%（最强基线） | [arXiv:2601.08158](https://arxiv.org/abs/2601.08158)，2026-01-13 | 一手（摘要） |

### 2.3 这些数字该怎么读

- **只能同论文内比较。** 基线模型、任务难度、成功判定都不同：AWM 的 +51.1% 相对是相对较弱的 BrowserGym；ReasoningBank 是在 Gemini-2.5-flash 上；REM 只有 +2.7pp。同一篇里 AWM 在 ReasoningBank 的实验表上为 44.1% vs RB 48.8%，并不支持“AWM 的 +51% 会复现到新模型”。
- **提升大小与起点强相关。** 起点低（WebArena 23.5%、GAIA 类长程任务）时提升空间大；起点已经 83%（Evolver）或 96%（SWE-bench Multilingual）时，只有小幅或零提升。对 sujinn 首版应该选“能做但第一次常失败”的任务，而不是已经 95% 的任务。
- **成本证据比成功率证据少。** 提供 token/成本或步数的：AWM（步数）、ReasoningBank（步数）、REM（加权 token/成本）、Evolver（token）、APC（成本/延迟）、ACE（延迟与 rollout 成本表述）。其余多为“未报 token/成本”，不能直接回答 ¥/成功任务。
- **真正的等预算对照只有两项半。** EMNLP 2026 对 AWM/ASI/RB 做了 token 匹配对照；Strategy Genes 做了“预算匹配的 Skill 片段”对照；REM、Evolver 比较了成本但未与“等预算更多步”对照。MetaFlowLLM 声称降低执行成本但未给数字。
- **额外的推理是常态。** 只有 APC 的“计划缓存”在净成本上明确下降；REM 在每任务成本上净降 17%，但前提是抽取/重排成本被压得很低且不每次注入长记录。把提取、裁判、检索、rerank、反思都算进去，是 sujinn 预算模型的必要条件。

### 2.4 引用的“经验”到底存了什么

把论文里的“记忆”拆成 5 类，避免把“有记忆”当成一个变量：

1. **轨迹/案例**：Synapse（完整成功轨迹）、Memento（问题/计划/标签）、ExpeL 的 retrieve 部分（成功轨迹 top-k）。
2. **工作流/技能骨架**：AWM（workflow）、MetaFlowLLM（MetaFlow 树）、WISE-Flow（带前置条件的动作块）、Mobile-Agent-E（Shortcuts）、SkillWeaver（API）、Voyager（可执行代码技能）。
3. **策略/洞察**：ExpeL（insights）、ReasoningBank（title/description/content）、ACE（playbook bullets）。
4. **失败约束/防坑**：ReasoningBank 的失败轨迹、ExpeL 的成功-失败对比、WISE-Flow 的对比日志、Evolver 的 AntiGene、Strategy Genes 的 AVOID。
5. **状态/进度**：REM 在环内的 gate；WISE-Flow 的进度对齐；Mobile-Agent-E 的 Notetaker。这不是跨任务“经验”，但会影响经验何时生效。

结论：**第 2/3/4 类才是对 sujinn 有直接价值的“可复用经验”**；第 1 类适合作少量示例或“卡住时”的昂贵后备；第 5 类应作为任务运行状态，不要混入经验库。

## 2.5 单列：拆解 / 工作流复用的证据

这部分直接对应“经验用于高效拆解任务”。拆解复用至少有四种实现：任务级工作流、分层 MetaFlow、带前置条件的动作块、计划模板缓存。

- **AWM：经验就是“可复用子程序”。** 从成功轨迹中抽取 workflow，把具体实体替换为占位符；还能把已有 workflow 当子目标，继续组合出更复杂的 workflow（“找到某地点”→“取得该地点的邮编”）。WebArena 上步数从 7.9 降到 5.9；跨模板子集 20.5→33.2。证据说明：**可复用的拆解骨架能同时提高成功率和缩短执行**。限制：只用成功轨迹；在线归纳需要评审调用；工作流增多会占上下文；跨域收益仍来自相似界面。
- **MetaFlowLLM：把拆解做成树，静态部分直接复用、动态子任务交给 agent。** 每个节点 = 静态执行 workflow + 动态子任务；用 RL 训练的 MetaFlowGen 生成/合并 MetaFlow；任务到来时先检索最近的节点再执行。AppWorld/WorkBench 是工具调用型企业任务，和 sujinn 的本地文件/工具任务最接近。可确认：成功率提升、TGC 提高；不可确认：绝对百分点、token 成本、对新任务的泛化。**对 sujinn 的直接启发是“模板复用 + 动态子任务”的分层，而不是原地运行 RL 训练器。**
- **WISE-Flow：拆解不仅要有步骤，还要有前置条件和错误恢复路径。** 用完整服务日志（用户/助手/环境事件）和成功-失败对比，归纳出里程碑 + 动作块 + 显式前置条件；执行时先对齐当前进度，再检查动作是否可行。这直接针对“计划对了但顺序/前置条件错”的失败。其代价是离线 3 轮归纳和执行时的检索/对齐；论文只给 Fβ 的至少 +3%（相对口径未核）。
- **APC：拆解本身的缓存。** 从已完成运行的计划阶段抽取 plan template，新任务到来时先用关键词匹配，再用轻量模型把模板适配成任务计划。平均成本 −50.31%、延迟 −27.28%，性能保持不变。它说明**“复用计划骨架”比“保存全部轨迹”有更直接的单位成本优势**；但前提是任务簇可标准化、适配模型足够便宜。
- **Mobile-Agent-E：手机上下文中可执行的微拆解。** Shortcuts 是带前置条件的原子操作序列（输入并回车、打开某页等），由经验反射器在任务后合成；Tips 是跨任务的教训。自进化提高 6.5pp，Shortcut 减少计算开销。问题在于它是多 Agent 框架、benchmark 自建、没有 token 账。
- **Strategy Genes：拆解要短，失败点要显式。** 约 230 token 的 Gene 含少量步骤和 AVOID 提示；2,500 token 的文档型 Skill 包在同一经验上反而 −1.1pp。虽为厂商 beta 报告，但它与 REM 的“形式优先”、Hu et al. 的“抽象更安全”方向一致，值得作为设计先验，不能当最终证据。
- **ACE：把策略积累成可增量改写的 playbook。** 防止“整篇重写后越写越短”（context collapse）；AppWorld 总均分追平头部生产 Agent。它不直接存“拆解流程”，但对“多次任务后如何更新经验而不丢失细节”有参考。

**综合判断（证据强度：中）**：拆解复用的正向证据比“存聊天记录/存案例”的正面证据更稳定，且有降本数字支撑；但强迁移只出现在任务模板相近或界面相似的场景。sujinn 应把“阶段分解 + 每步验收 + 前置条件 + 失败约束”作为经验的最小骨架；动态部分留给主 Bot 在当前环境里执行。

## 3 争议与反证

1. **等预算下可能没有净收益。** EMNLP 2026 在 4 个 WebArena 域 × 3 个模型（Gemini 3 Flash、GPT-5.4-mini、Qwen 3.6-27B）上，把 AWM/ASI/ReasoningBank 与“同 token 多走几步”的普通基线比较：普通基线在总成功率上打平或超过，且往往更省 token；WorkArena-L1 趋势相同；run-to-run 方差大到足以改变结论。**这不是“记忆无用”，而是“把记忆注入成本算进去后，收益未必优于把预算用于更多执行”。**
2. **原始轨迹会负迁移，尤其是困难任务。** Hu et al.（2026-04，working paper）在 ALFWorld/BabyAI 连续任务上：ALFWorld A→B raw 轨迹 FWT −9.5、insight +6.5；B→A 上 insight 也出现 −2.5 的轻微负迁移；BabyAI 同向。更细的粒度并不总是更好：某些设计强前向迁移同时造成严重遗忘。REM 也发现原始 oracle 轨迹不提升解决率且成本 +70%。Memento 的自述消融还提示 CBR 在部分开放域设定下可能伤害性能（检索片段；数值口径未核）。**“存案例”必须区分形态，且长期记忆存在“检索污染/上下文竞争/记忆稀释”。**
3. **REM 的结果“方向一致但统计不显著”。** +2.7pp、p=0.22，作者自己把主证据放在一致性（每个重复都高于无记忆）与检索/成本上。**不要把 2.7pp 当作已确认的效果大小**；它的最大启示是形式与生命周期，而不是一个可靠的成功率增益。
4. **能力区间效应：记忆可能只帮“中等能力”的模型。** REM 作者在摘要/引言中明确说：同一记忆帮助中等能力 agent，却让最强模型付出代价（“the same memory that helps mid-capability agents costs the strongest ones”）；我未取得该节的具体模型与幅度。**如果 sujinn 未来采用很强的模型，记忆的价值可能下降；更强模型可能不需要那么多经验。**
5. **Evolver 的选择性偏差。** 320 对是从 16 个配置中筛出的“有有效结果且 token 记录完整”的诊断集，且“任务选择还考虑了观察到的结果改善与 token 使用”，不是随机样本；Gene 检索优先同任务旧轨迹；明确不做未见任务泛化；token 账不含经验提取等外部开销。**其 +4.38pp/−24.24% 是“同任务、换一个新会话”的收益，不是跨任务“学会一项新能力”的收益。**
6. **MetaFlowLLM 的迁移未验证、RL 依赖重。** 论文依靠查询相似历史任务的经验树节点，未见“全新任务/跨领域”证据；MetaFlowGen 需要 RL 训练，手机上不可行也难复现。**对 sujinn 只能借结构，不应把“训练生成器”写进首版。**
7. **Memento 的“等预算”说法未能核实。** arXiv 版没有等预算对照；搜索索引到的 OpenReview 扩展稿片段称“matched-budget advantage”，并提到 GPT-4.1 规划器/o4-mini 执行器的 OOD 增益，但本环境无法打开该 PDF，具体设置与数字不确认。**在手机端选型前，需要拿到原文或自行复现，不能把“等预算有效”当事实。**
8. **失败教训可能是错的。** ExpeL 的 insights 是 LLM 从成功/失败对中抽出的自然语言规则，原始论文没有对每条规则做反事实验证；有二手批评指出其“教训”部分是未验证的反事实，迁移实验还把源任务 insight 用 GPT-4 重新改写。ReasoningBank 也依赖 LLM-as-a-Judge 标注成功/失败；Judges 的错误会写入长期记忆。Evolver 的采集默认把自动草稿标为未验证并进入隔离/审核，是更好的工程实践。
9. **“更长的技能文档”可能有害。** Strategy Genes 的 2,500 token Skill −1.1pp vs 230 token Gene +3.0pp；这不是说 Anthropic Skill 文档格式在所有场景都无用，而是**在固定上下文、固定模型、单次任务控制的设定下，文档可读性不等于控制信号密度**。厂商自研、单领域，需谨慎外推。
10. **上下文坍塌与短期识别。** ACE 记录了单体重写把 18,282 token 上下文压到 122 token 后性能骤降的事故；记忆需要增量、结构化、可审计的维护，而不是每次让模型“总结一下历史”。这也解释了为什么 REM 用“阶段字段 + 确定性渲染”而不是自由摘要。

## 4 对 sujinn 的设计含义

### 4.1 产品与架构

- 用户的单一主 Bot 就是执行者。**经验复用是内部机制，不暴露工作区/项目/会话/Bot 数量**；与多 Agent 无关。证据里成绩最好的是单 Agent + 外部经验模块（AWM、ReasoningBank、REM、Evolver）；Mobile-Agent-E 的多 Agent 架构不是其长记忆有效的必要条件，Tips/Shortcuts 可单独实现。
- 第一屏不需要“记忆管理”。用户只需看到“已验证的长期做法”在一个不打扰的“经验”入口，可看、可改、可删；默认不弹审批。
- 首版不要引入：RL 训练 MetaFlowGen、学到的案例检索策略、双 LLM 规划器-执行器、每步状态抽象 LLM。它们要么需要训练，要么显著增加每任务调用，与手机端成本冲突。

### 4.2 建议的经验对象：Task Playbook（任务剧本）

存储一条经验约 200–500 token，结构固定，便于检索、diff、审计与缓存：

```yaml
id: feat-001
task_type: "表格整理/对账"                # 检索键
applies_when:
  input: ["xlsx", "csv"]
  environment: ["local-shell", "python"]
  constraint: ["无需联网"]
phases: ["理解需求", "检查列结构", "清洗", "核对", "输出"]
steps:
  - phase: "检查列结构"
    action: "先读取前 5 行与列名，确认金额列和时间列"
    check: "列存在且日期格式可解析"
preconditions: ["文件可写", "存在目标目录"]
avoids:
  - trigger: "金额列含货币符号"
    warning: "不要直接 to_numeric；先去除符号/千分位"
validation:
  - "输出文件存在"
  - "行数与输入一致"
  - "抽样 3 行金额相等"
optional_shortcut:
  name: "xlsx_clean_amount"
  preconditions: ["pandas 可用"]
  verified_on: ["2026-11-02"]
provenance:
  source_tasks: ["task-42", "task-57"]
  success: 4
  failure: 1
  last_verified: "2026-11-02"
  confidence: medium
```

设计要点：

- **用参数占位符，不存用户数据。** 例如 `{file_path}`、`{sheet_name}`、`{日期的YYYYMMDD}`，而不是具体路径/姓名/金额。
- **每步有 check**：验收优先用确定性检查（文件存在、字段齐全、测试通过、链接可打开），不用 LLM 自评作为唯一成功信号。Memory 的“成功”必须是任务验收成功，否则错误经验会被反复强化。
- **失败经验写成 AVOID**，附触发条件与修正动作；不要写成“上次失败了”的长故事。
- **验证计划（validation）是一等公民**，这来自 REM 的 “validation failure gates recall” 与 Evolver 的 validation plans：下一步的成功靠可检查的闭环，而不是靠模型自信。
- **可选 Shortcut**：只有当某子步骤完全确定、可重复执行、环境可检测时，才升级为可执行片段；要有前置条件与 `verified_on`；类似 Mobile-Agent-E 的 Shortcuts/WISE-Flow 的 action blocks。首版先用 Python/Bash 模板，不要一上来做全自动“技能合成”。

### 4.3 写入与维护

- 触发：任务验收通过或确认失败后，各处理一次。**没有验收结果的运行不写入**。
- 抽取：优先让主 Bot 在同一次任务收尾时输出一条结构化经验（不另开昂贵调用）；需要时用便宜模型抽取；不从聊天全文自动总结。
- 写入前：去重（相同 `task_type` + 类似步骤合并）、校验（每条 avoid 有触发条件）、来源标记、初始置信度低。
- 审核：自动抽取的经验进入候选/隔离，经过一次成功复用后再提升；Evolver 的隔离/审核/吊销和 ReasoningBank 的成功-失败双来源可直接借鉴。
- 遗忘/淘汰：近 N 次复用成功率为零或任务环境变更（软件版本、文件格式、API）时降权；出现过期建议的负面反馈时吊销；不保留“永远正确”的经验。REM 的“一次注入后逐出”、Hu et al. 的 stability-plasticity 提醒：经验的长期维护比“存得越多”更重要。

### 4.4 检索与注入

- **默认两种触发**：①开始规划时，按 `task_type`/输入类型/环境过滤后，用本地 embedding 或 BM25 取 top 1–3；②规划失败、校验失败或重试时，再取 top 1 并允许附一条短失败教训。不要每个 step 都检索。
- **分层注入**：先注 200–500 token 的阶段化剧本；过程性实现记录/完整示例只在“卡住”时取，用完即弃，不留在本轮前缀里（REM 的 gate + eviction）。这能同时降低 token 与注意力干扰。
- **保持缓存前缀稳定**：动态经验不要插在系统提示与工具定义之前破坏 KV-cache；把稳定前缀固定，经验放在紧跟任务的消息层，或作为独立的可缓存块，并记录缓存命中率。记忆的隐性成本（缓存命中下降）必须计入。
- **排序用嵌入/BM25 即可**：首版不必为 rerank 额外调用 LLM。REM 的 rerank 收益未单列（其手写 schema→发现 schema 为 66.7→68.7；余弦检索单独为 62.6），且检索单元只有约 300 token，增加一次 LLM rerank 对手机端不划算。
- **长度上限**：单条经验 ≤ 600 token，单次注入 ≤ 1,200 token；超过额度就拆小，并强制淘汰旧条目。注入的 token 计入任务预算。

### 4.5 成本模型、指标与实验

- 任务账本记录：输入/输出/缓存 token、调用次数、步数、重试、墙钟、验收结果、人工接管、是否使用经验、命中哪一条、经验注入 token。核心指标：**一次验收通过率、¥/成功任务、P50/P90 时延、记忆命中率、缓存命中率、错误经验触发率**。
- 经验抽取/维护也要计成本：按月统计抽取、审核的 token 与请求数；按“每个被复用成功的任务”分摊。
- 最小对照只做 4–5 组：A 无经验；B Task Playbook（人工先写 30 条，后续自动抽取）；C 等预算多走几步/多试；D Playbook + 失败 gate（选择性注入）；可选 E raw 轨迹/完整案例。同一模型、同一预算、每任务 ≥3 次重复，30–50 个真实任务。判定门槛先写死：B 优于 C 且 ¥/成功任务下降才上线。
- 手机上要加：经验库的读取延迟/存储大小、首次任务冷启动、嵌入模型的内存占用、proot 下的并发限制。这些公开论文都没有测。

### 4.6 单位成本收益排序（综合判断，非某篇论文的测量值）

| 排名 | 形态 | 单位成本收益理由 | 证据 |
| --- | --- | --- | --- |
| 1 | **阶段化任务剧本（200–500 token）+ 失败防坑清单 + 验收检查**，按需注入 | 存储/注入/抽取都最小；形态证据在 REM、Gene、Hu et al. 方向一致；可由弱/中模型使用；适合手机存储与文本任务 | 中；REM 的成功率不显著，但成本与形式证据较强 |
| 2 | **计划模板缓存 + 轻量适配**（Task Playbook 的计划层） | 直接复用“拆解骨架”，在多个真实应用上成本 −50.31%、延迟 −27.28% 且性能保持；不需要每任务重新规划 | 中；APC 摘要级结果，需本地复现 |
| 3 | **结构化策略/洞察条目**（title/description/content，含失败教训；top-k） | 成功增益较大（RB +8.3pp），但需要裁判/抽取/检索，且按任务重复度收益递减 | 中；RB 无等预算对照；EMNLP 反证 |
| 4 | **案例库 + 学到的检索策略**（Memento 型） | 长程研究任务有实际提升；但双阶段调用、案例库增长、检索训练成本高；OOD 仍有收益 | 中；成本与等预算未核；在手机上偏重 |
| 5 | **可执行技能/快捷动作**（Voyager、SkillWeaver、Shortcuts、Agent KB 型） | 固化子程序，可能在重复界面任务上最省调用；但生成、验证、版本维护成本高，跨环境脆弱 | 中；移动端只有 Mobile-Agent-E 等间接证据 |
| 6 | **文档型技能包（通常 2,500 token 以上）** | 可读/可审，但在有限预算内控制密度低；Gene 对照中 −1.1pp | 中（厂商 beta，需警惕外推） |
| 7 | **原始成功轨迹/全量案例** | 检索噪声大、上下文成本高、在困难任务上负迁移；即使 oracle 检索也未必提高解决率 | 强（反向） |

> 该排序的“单位成本”= 每任务边际 token/延迟（含注入、抽取、检索的摊销）÷ 成功率增量。公开研究没有统一测量，因此这是证据综合，不是可直接引用的数值结论。若只选一个：**第 1 项**，并把第 2 项作为它的缓存实现。

### 4.7 验证假设（优先于大改）

- H1（形态）：同一任务上，200–500 token 的阶段剧本 + AVOID + 验收，在固定预算下优于完整轨迹/2,500 token 文档；¥/成功任务不升。
- H2（时机）：任务开始注入 + 失败 gate 优于每步注入/全量注入；REM 的 gating 与 eviction 在本地任务上应能减少 token 并保持或提升成功率。
- H3（拆解）：Task Playbook 的“阶段 + 前置条件 + 验收”优于仅存成功轨迹；错误主要集中在错的前置条件/顺序而非措辞。
- H4（失败经验）：经确认的 AVOID 条目比泛化“教训”更降重试；未经验证的失败教训应被隔离。
- H5（模型区间）：在便宜/中档模型上收益最大；换最强模型时收益可能缩小甚至为负，需在模型路由前复测。
- H6（拆解复用 vs 等预算）：如果固定预算下“多试几步”的打平甚至超过 Task Playbook，则应把预算优先给执行重试，把经验只用于降低前置探索，而不是维持一个昂贵的记忆服务。

## 5 未验证 / 风险

- **所有核心证据都不在手机本地 Linux 文件任务上。** 手机任务的文件格式、权限、中文文档、proot 性能、无网环境都未被这些论文覆盖；不能把 WebArena/AppWorld 的 +percent 直接换算为 sujinn 的收益。
- **等预算证据仍薄。** 除 EMNLP 2026 的 Web 研究外，没有找到在手机或文件任务上“记忆 vs 更多执行步数”的固定预算实验；APC 是成本结果而非等预算对照。
- **成功率提升的统计性不足。** REM 的 +2.7pp 不显著；Evolver 是选择性诊断集；很多论文只报单次运行或平均值；run-to-run 方差在 EMNLP 2026 中被指出具有决定性。
- **Memento 的等预算优势未核实。** OpenReview 扩展稿（id=2m6MEupzHI）片段提到 matched-budget，但原文在本次环境打不开；论文的 GAIA/标的也不代表手机任务。等待取得全文或自行实验。
- **厂商与 beta 报告。** Evolver、Strategy Genes 来自 EvoMap 团队，Evolver 依赖同任务经验优先检索，Strategy Genes 是 45 个科学编程场景的 beta 技术报告；它们有启发性，但不是独立复现证据。
- **迁移性有上限。** AWM 在跨域上提升但绝对成功率仍低；Synapse 跨域 Step SR 很低；MetaFlowLLM 未做真正的新任务泛化；Evolver 明确不做未见任务；Memento 的 OOD 仅限特定协议。**“能迁移”是条件性的，不是经验记忆的默认属性。**
- **失败记忆与提示注入。** 经验文本可能包含旧文件里的指令性内容（prompt injection）、密钥/隐私、过期路径；写入前要脱敏、抽取结构化字段、限制可执行动作；经验库应视为“用户数据 + 不可信文本”的混合体。
- **长期稳定性。** Hu et al. 的 stability-plasticity 结论提示：随着经验增长，上下文竞争、检索污染、遗忘会显现；需要淘汰、版本、冲突检测。上一轮调研提到的 DejaVuBench 长任务流不稳，本稿未重核，但方向一致。
- **抽取与裁判的质量。** ReasoningBank/ExpeL 的裁判或洞察模型也会犯错；本稿没有独立测量误标率。上线前需用人工标注的 20–30 条历史轨迹校准。
- **成本遗漏。** 多数论文不计经验抽取、维护、审核、rerank 的成本；Evolver 明确不计；APC 只给平均。sujinn 必须把抽取和维护成本放进总成本，否则“记忆省钱”是假象。
- **模型能力区间。** 如果未来接入的模型已经很强，可能落入 REM 所说的“最强模型上记忆反而增加成本”的区间；需要针对具体模型复测。
- **同名与本轮未取到的原文。** Memento 的扩展稿、ExpeL 原表、MetaFlowLLM 的 token 数字、WISE-Flow 的完整成功率表、APC 的基准/模型明细，本次未取得可复核原文。

## 6 来源清单

- [Voyager](https://arxiv.org/abs/2305.16291)（arXiv:2305.16291，2023-05/10）
- [ExpeL](https://arxiv.org/abs/2308.10144)（AAAI-24；v3 2024-12-20）
- [Synapse](https://arxiv.org/abs/2306.07863)（ICLR 2024；v3 2024-01-19）
- [Agent Workflow Memory](https://arxiv.org/abs/2409.07429)（2024-09-11）
- [MetaFlowLLM（NeurIPS 2025）](https://proceedings.neurips.cc/paper_files/paper/2025/hash/5c882988ce5fac487974ee4f415b96a9-Abstract-Conference.html)
- [Memento](https://arxiv.org/abs/2508.16153)（v2 2025-08-25）；[OpenReview 扩展稿（未能打开）](https://openreview.net/pdf?id=2m6MEupzHI)
- [ReasoningBank](https://arxiv.org/abs/2509.25140)（ICLR 2026；v2 2026-03-16）
- [REM](https://arxiv.org/abs/2610.27377)（NeurIPS 2026 CLEA workshop；2026-10-19）
- [Evolver](https://arxiv.org/abs/2611.07595)（2026-11-05）
- [From Procedural Skills to Strategy Genes](https://arxiv.org/abs/2604.15097)（v4 2026-09-17）
- [Agentic Context Engineering](https://arxiv.org/abs/2510.04618)（ICLR 2026；v3 2026-03-29）
- [Agentic Plan Caching](https://arxiv.org/abs/2506.14852)（NeurIPS 2025；v2 2026-01-26）
- [Mobile-Agent-E](https://arxiv.org/abs/2501.11733)（2025-01-20）
- [WISE-Flow](https://arxiv.org/abs/2601.08158)（AACL Findings 2026；2026-01-13）
- [SkillWeaver](https://arxiv.org/abs/2504.07079)（2025-04-09）
- [Agent KB](https://arxiv.org/abs/2507.06229)（v5 2025-10-27）
- [When Continual Learning Moves to Memory](https://arxiv.org/abs/2604.27003)（2026-04-29，working paper）
- [Are Online Skill and Memory Modules Always Worth Their Tokens?](https://aclanthology.org/2026.emnlp-main.1657/)（EMNLP 2026）
- 二手核对：ExpeL 阅读笔记（[journal-club](https://github.com/fundamental-research-labs/journal-club/blob/5983e6dcb8150760ef70b25e3f827f04f13981df/journal-clubs/2026-09-18-self-evolving-agents/research/notes/2023-expel.md)，2026-09-18）；ExpeL FEVER 迁移数字的二手批判材料（检索片段，未取得全文）
- 同名前作/易混：MEMENTO 长上下文压缩（[arXiv:2611.00244](https://arxiv.org/abs/2611.00244)）不作为经验复用证据。

> 说明：本文所有提升、成本与模型数字均以所引页面为准；未做本地复现。对 sujinn 的建议是研究性建议，不是已在本仓库验证的实现方案。
