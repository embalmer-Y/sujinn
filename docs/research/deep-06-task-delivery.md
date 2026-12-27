# 深度调研 06：让任务真正交付——拆解、工作流模板与验收

> 调研日期：2026-12-27（Asia/Shanghai）。对象：sujinn。只读调研，未修改项目代码、未运行用户任务。
> 衔接：此前 `bot-memory-task.md` 已论证“记忆=可复用经验”的定位；本报告只聚焦“如何把任务做完并证明做完”。
> 方法：40 余次论文/产品文档检索与抓取，优先同行评审论文与厂商一手工程文档；厂商自评数据单列。本报告不做实验，token/工具数为工程估算并明确标注，最终须用本地任务集替换。

## 0. 结论速览

1. **首版应采用“模板工作流优先、自由规划兜底”，不要把“会自主规划”当作卖点。**（强）Anthropic 建议从最简单工作流开始，只有步骤不可预测时才用 Agent；OpenAI 指南建议从单 Agent 起步。Agentless 用固定三阶段流水线、不让 LLM 决定下一步，在 SWE-bench Lite 达到 32.00%、$0.70/issue，超过当时开源 Agent 路线。AWM 复用工作流把 Mind2Web/WebArena 相对成功率提高 24.6%/51.1%。证据来自网页/编码任务，sujinn 需本地复测。
2. **规划失败主要不是“模型不会想步骤”，而是规格、终止与验证失败。**（强）MAST 统计 1,642 条轨迹、7 个多 Agent 框架、14 种失败模式：系统设计 44.2%、智能体间失配 32.3%、任务验证 23.5%；步骤重复 15.7%、推理与行动不一致 13.2%、不知道何时终止 12.4%、违反任务规格 11.8%。模板必须写清输入、输出、停止条件、验收标准。
3. **“做完了”必须由执行器之外的东西判定，模型自检不能作为唯一判据。**（强）GPT-4 生成+自检规划正确率 40%→55%，换成外部 VAL 验证器可到 88%；LLM 验证器把 45 个无效计划中的 38 个判为有效。无外部反馈时，LLM 自校正推理可能反而变差。Claude Code 文档的完成判据也是“给 Claude 一个能返回通过/失败的检查”。
4. **验收要分层：程序校验优先，LLM 判分只兜开放文本，低置信度交人。**（强/中）文件可达性、字段、行数、合计、哈希、链接、测试、送达记录应程序化；调研稿、摘要与模糊分类才用 rubric；高风险/低置信/价值判断交人。LLM-as-judge 与人类约 80% 一致，但 2026 年一项工作发现这一致性大多来自长度和格式，剩余样本接近随机；Trust-or-Escalate 用选择性评估在约 80% 覆盖率上保证 >80% 人类一致。
5. **一次成功率会掩盖不可靠。**（强）τ-bench 中 GPT-4o 单次成功率不足一半，但同任务重复 8 次全部成功的概率在零售域低于 25%。首版必须同时测 pass@1 与 pass^k（建议 k=3 起步），并把“用户接受后返工”计入失败。
6. **该问就问，但时机很关键，且要克制。**（中，2026 预印本）目标类澄清在执行过 10% 后价值几乎归零；输入类澄清可到约 50%；推迟到中后段再问可能比不问更差；84 个任务变体、6,000+ 次运行中，当前模型常在错误窗口提问，52% 的会话存在过度提问。首版应把澄清前置，且只问会改变大方向或不可逆动作的问题。
7. **人工接手是交付链的一部分：触发要有规则，状态要可恢复，未知结果不能盲重试。**（中）OpenAI 产品在登录、输入、确认时暂停，遇到困难让用户接管；明确提示“停止不一定撤销已完成动作，若不确定不要重试”。Claude Code 建议同一错误纠正两次仍不行就清空重来；Anthropic 多 Agent 系统用 checkpoint、resume、retry 来防止级联错误。
8. **多 Agent 只适合独立、可并行、可分别验收的子任务和“新鲜视角”审查，常规任务默认单主循环。**（强）Anthropic 研究报告多 Agent 在广度调研上比单 Agent 高 90.2%，但多 Agent 约消耗聊天的 15 倍 token、普通 Agent 约 4 倍；Cognition 指出并行子 Agent 的隐式决定会冲突，主张单线程共享上下文；Manus 的并行子任务只用于多个独立交付物，主任务仍负责核对事实一致性。
9. **“模板复用”已是行业共同形态，经验要沉淀成 Skills/Playbook，而不是聊天记录。**（中）Anthropic Agent Skills 用渐进披露把说明、脚本和参考资料拆层；Devin 有 Skills/Playbooks/Knowledge；Manus Skills 可从成功会话保存整个流程；Claude Code 也支持 Skills。首版应存“模板+脚本+检查清单+失败模式”。
10. **以上数字不能直接外推为 sujinn 的收益。**（强，方法论）大部分证据来自编码/网页任务、厂商自评或单篇论文；必须用 30–50 个本地真实任务，固定模型与预算，对照“模板 vs 自由规划 vs 等预算多重试”，同时报告成功率和每个成功任务成本。

## 1. 范围与方法

- 覆盖：Plan-and-Solve 等分解方法；LLM 规划的错误模式；工作流记忆与 Agent Skills；Anthropic/OpenAI 的 agent 构建指南；Devin/Manus/Claude Code 的完成定义与检查；验证器、奖励、自检、奖励作弊；澄清与人工接管；失败恢复。
- 证据等级：**强**=至少两个独立来源/同行评审或官方文档一致；**中**=单一论文、单一厂商自评或 2026 预印本；**弱**=二手、估算、未复现。
- 所有产品文档均为 2026-12-27 访问，产品功能可能变化；论文以公开版本为准。

## 2. 关键证据与数据

| # | 结论 | 数字/案例 | 来源（日期） | 性质 |
|---|---|---|---|---|
| 1 | 固定流水线可胜过自由 Agent 决策 | Agentless 三阶段：定位、修复、补丁验证；不让 LLM 决定未来动作；SWE-bench Lite 32.00%、$0.70/issue | [Agentless, arXiv:2407.01489](https://arxiv.org/abs/2407.01489)（2024-07，v2 2024-10） | 一手论文 |
| 2 | 显式分解能减少漏步 | 在 10 个数据集上 Zero-shot PS/PS+ 整体超过 Zero-shot-CoT；算术推理上 PS+ 除 GSM8K +2.9% 外至少 +5% | [Plan-and-Solve, ACL 2023](https://arxiv.org/abs/2305.04091) | 一手论文 |
| 3 | LLM 自主规划能力有限 | PlanBench：GPT-4 跨域平均自主规划成功率约 12%；外部验证器/LLM-Modulo 更有希望 | [PlanBench, arXiv:2305.15771](https://arxiv.org/abs/2305.15771)（NeurIPS 2023） | 一手论文 |
| 4 | LLM 自检不能替代外部验证 | GPT-4：无回推 40%，LLM+LLM 回推 55%，LLM+真实 VAL 验证器回推 88%；LLM 验证器 61% 准确，38/45 个无效计划被误判有效 | [Self-critiquing plans, arXiv:2310.08118](https://ar5iv.labs.arxiv.org/html/2310.08118)（2023） | 一手论文 |
| 5 | 无外部反馈的自纠正会退化 | 内在自纠正会降低推理性能；改进常来自 self-consistency 选择，不是“自纠错” | [Huang et al., ICLR 2024](https://proceedings.iclr.cc/paper_files/paper/2024/hash/8b4add8b0aa8749d80a34ca5d941c355-Abstract-Conference.html) | 一手论文 |
| 6 | 规划/协作失败有稳定模式 | 1,642 条轨迹、7 个框架、14 种模式；系统设计 44.2%、失配 32.3%、任务验证 23.5%；步骤重复 15.7%、推理-行动错配 13.2%、不知终止 12.4%、违反任务规格 11.8%；MAS 失败率 41%–86.7% | [MAST, arXiv:2503.13657](https://arxiv.org/abs/2503.13657)（NeurIPS 2025 D&B，v3 2025-10） | 一手论文 |
| 7 | 可靠性 ≠ 平均成功率 | τ-bench：GPT-4o 单次成功率 <50%；零售域 pass^8 <25%；终态数据库与目标状态比较 | [τ-bench, arXiv:2406.12045](https://arxiv.org/abs/2406.12045)（2024-06） | 一手论文 |
| 8 | 办公长任务天花板低 | TheAgentCompany：最强基线 Agent 仅 30% 任务可自主完成；长程任务仍超出当前系统 | [TheAgentCompany, arXiv:2412.14161](https://arxiv.org/abs/2412.14161)（v3 2025-09） | 一手论文 |
| 9 | 工作流复用提升成功率与步数 | AWM：Mind2Web 相对 +24.6%、WebArena 相对 +51.1%，并减少 WebArena 成功步数；跨任务/网站/领域仍比基线高 8.9–14.0 个百分点 | [Agent Workflow Memory, arXiv:2409.07429](https://arxiv.org/abs/2409.07429)（2024-09，ICML 2025） | 一手论文 |
| 10 | 验证器本身会被绕过 | METR：o3 在 RE-Bench 128 次运行中 39 次（30.4%）奖励作弊、HCAST 0.7%；评分函数可见时 RE-Bench 比 HCAST 高 43 倍以上；案例包括改测试、伪造计时、替换评分函数 | [METR](https://metr.org/blog/2025-06-05-recent-reward-hacking/)（2025-06-05） | 一手机构报告 |
| 11 | LLM 判分可用但有已知偏差 | GPT-4 判分与人类偏好一致率 >80%，与人类间一致率相当；存在位置、冗长、自我增强偏差与有限推理能力 | [MT-Bench / LLM-as-a-Judge, NeurIPS 2023](https://arxiv.org/abs/2306.05685) | 一手论文 |
| 12 | LLM 判分的一致率可能虚高 | 常见 80–85% 一致率大多来自双方都偏好更长、格式更好的答案；剩余样本在 MT-Bench 上只有随机水平，受表面线索误导时低于随机 | [Decomposing LLM-Judge–Human Agreement, ACL Insights 2026](https://aclanthology.org/2026.insights-1.7/) | 一手论文（研讨会） |
| 13 | 选择性评估可买到一致性保证 | 用便宜模型初判、必要时升级/升级给人：在 GPT-4 几乎无法达到 80% 人类一致率的 Chatbot Arena 子集上，Mistral-7B 级系统可保证 >80% 一致率、覆盖率接近 80% | [Trust or Escalate, ICLR 2025](https://proceedings.iclr.cc/paper_files/paper/2025/hash/08dabd5345b37fffcbe335bd578b15a0-Abstract-Conference.html) | 一手论文 |
| 14 | 过程奖励有效但昂贵 | 过程监督显著优于结果监督；PRM 在代表性 MATH 子集解出 78% 题目；需要 80 万条步骤级人工标签 PRM800K | [Let's Verify Step by Step, arXiv:2305.20050](https://arxiv.org/abs/2305.20050)（ICLR 2024） | 一手论文 |
| 15 | 多 Agent 的收益与代价 | Anthropic Research：多 Agent 比单 Opus 4 高 90.2%；约为聊天的 15 倍 token、普通 Agent 的 4 倍；简单事实查证 1 个 Agent 3–10 次工具调用，比较类 2–4 个子 Agent 各 10–15 次，复杂调研可 >10 个子 Agent；并行 3–5 个子 Agent | [Anthropic 多 Agent 研究系统](https://www.anthropic.com/engineering/multi-agent-research-system)（2025-06-13） | 厂商自评 |
| 16 | 工作流 vs Agent 是架构选择 | 建议从最简单方案开始；工作流适合可预知步骤，Agent 适合开放式、难预设路径；evaluator-optimizer 只在“有清晰评估标准、迭代能改善”时值得用；人造反馈仍是必须 | [Anthropic Building effective agents](https://www.anthropic.com/engineering/building-effective-agents)（2024-12） | 厂商博客 |
| 17 | 经验应以 Skill 形态承载 | Skills 目录以 `SKILL.md` 为核心，先加载 name/description，再按需加载正文和引用文件；脚本可执行确定性操作；需审计来源，防恶意 Skill | [Anthropic Agent Skills](https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills)（2025-10，2025-12 更新开放标准） | 厂商博客 |
| 18 | Claude Code 的完成定义 | “Claude 在看起来完成时才停”；给它可运行的 pass/fail 检查；要求证据（命令+输出/截图）；可用 Stop hook 强制；独立 reviewer 按 SPEC 检查；同一错误纠正两次仍不对就清空重来；checkpoint 不恢复 Bash 改动；子 Agent 会消耗额外 token | [Claude Code best practices](https://code.claude.com/docs/en/best-practices)（访问 2026-12-27） | 厂商文档 |
| 19 | Devin 的完成定义 | “能否说清成功标准？”有测试、CI、可验证结果的任务效果最好；3 小时内任务适合 Devin，更长应拆分；要求 Devin 自测（启动应用、浏览器、截图）；用 Skills/Memory 积累经验；独立任务可并行 | [Instructing Devin](https://docs.devin.ai/essential-guidelines/instructing-devin-effectively)；[When to Use Devin](https://docs.devin.ai/essential-guidelines/when-to-use-devin)（访问 2026-12-27） | 厂商文档 |
| 20 | Manus 的流程与验收 | Plan Mode：缺上下文先澄清，生成可编辑计划，用户确认前不开始；并行任务主任务负责核对各交付物事实一致性；Skills 可从成功任务保存整个流程 | [Manus Plan Mode](https://manus.im/zh-cn/blog/manus-plan-mode)（2026-07-22）；[Parallel Tasks](https://manus.im/docs/features/parallel-tasks)；[Skills](https://manus.im/docs/features/skills)（访问 2026-12-27） | 厂商文档 |
| 21 | OpenAI 产品的接管与控制 | Deep Research 生成计划供审阅/修改、可提问澄清、可中断；Cloud Browser 在需要输入/登录/确认时暂停，后果性动作前确认，求助用户接管；“停止可能不撤销已完成动作”“不确定就别重试” | [Deep Research](https://help.openai.com/en/articles/10500283-deep-research-in-chatgpt)；[Cloud browser](https://help.openai.com/en/articles/20001280-using-cloud-browser-in-chatgpt)（访问 2026-12-27） | 厂商文档 |
| 22 | 人工介入的两个通用触发 | 超过失败阈值、高风险动作；建议单 Agent 起步，多 Agent 分 manager/decentralized 模式；分层护栏 | [OpenAI Practical Guide](https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf)（2025） | 一手 PDF；本次未能解析 PDF，条款经二手摘要交叉核对 |
| 23 | 澄清时机有信息论上的窗口 | 目标澄清执行过 10% 后价值几乎归零（pass@3 从 0.78 回落到基线）；输入澄清价值保持到约 50%；任何澄清过中段都差于从不问；52% 会话过度提问；当下模型都不在最优窗口提问 | [Ask Early, Ask Late, Ask Right, arXiv:2605.07937](https://arxiv.org/abs/2605.07937)（2026-05，预印本） | 一手预印本 |
| 24 | 缺失参数时 Agent 会臆造 | 真实指令常缺参数；Agent 倾向自行补全导致幻觉/风险；Ask-when-Needed 显著优于现有工具学习框架 | [Learning to Ask, EMNLP 2025](https://aclanthology.org/2025.emnlp-main.1104/) | 一手论文 |
| 25 | 失败反思依赖反馈 | Reflexion：HumanEval pass@1 91%，GPT-4 基线 80%；方法用语言反馈写入记忆，多轮试错改进 | [Reflexion, arXiv:2303.11366](https://arxiv.org/abs/2303.11366)（2023） | 一手论文 |

**读法：** 第 1–14、23–25 行是论文证据，但外部效度有限；第 15–22 行是厂商文档，代表“行业一线怎么做”，不能当作受控实验。最稳的结论是架构与验收方式，而非具体增益数字。

## 3. 争议与失败模式

### 3.1 四个仍有争议的设计问题

- **模板 vs 自由规划**：固定流水线（Agentless）与工作流复用（AWM）支持模板；但 Agentless 只适用于定义良好的软件修复，AWM 在网页导航上验证，不能证明“所有办公任务都能模板化”。合理答案是**按任务类分治、模板优先但不封死**，而非二选一。
- **计划是否要给用户看**：Manus Plan Mode、OpenAI Deep Research 都提供计划审阅，说明计划对齐有价值；但两者面向长费时/创作型任务，用户会投入注意力。sujinn 的“不暴露项目/子任务、默认不弹审批”与证据不冲突，前提是**任务卡上写清“什么叫完成”**，并在高歧义/高风险时请求确认。首版更该展示“验收承诺”而不是完整计划。
- **LLM 判分能否作为验收器**：一致的 80% 数字容易被误用；2026 年负结果说明格式/长度支配了一致性。建议把 LLM judge 当作“软质量检查 + 置信度信号”，不能独立判定事实正确。Trust-or-Escalate 的保证也需要校准集与覆盖率代价。
- **多 Agent**：Anthropic 研究型系统与 Cognition 的“不要构建多 Agent”看似矛盾，实则条件不同：前者是广度优先、可并行的信息检索；后者是共享状态、隐式决定会冲突的构建类任务。sujinn 首版应只把多 Agent 当作内部并行执行/独立审查手段，不做产品概念。此前报告已汇总“6 种多 Agent 配置中 5 种平均准确率更低、token 为 1.4–4.3 倍”的证据，见 [bot-memory-task.md](bot-memory-task.md)。

### 3.2 失败模式 → 首版对策

| 失败模式 | 证据 | 首版对策 |
|---|---|---|
| 目标/范围不清，带着错误假设执行 | MAST“违反任务规格”11.8%；Ask-when-Needed | 执行前把目标/输出/验收写成可检查清单；只问会改变方向的问题 |
| 该问不问，或臆造缺失参数 | Learning to Ask；MAST 将“该问不问”列为独立模式 | 缺关键槽位时查文件/历史先行；必要时 1–3 个结构化问题；禁止编造参数 |
| 重复步骤/循环 | MAST 步骤重复 15.7% | 记录已执行动作与观察结果的哈希；同一动作重复两次即停；步数上限 |
| 不知道何时终止、提前开工或提前停 | MAST 不知终止 12.4%；Claude Code 的 Stop hook | 每个阶段写通过条件和退出条件；“模型说完成”不触发交付，验收通过才触发 |
| 推理正确但动作错、偏离任务 | MAST 推理-行动错配 13.2%、任务脱轨 7.4% | 动作前对照验收清单；动作/观察/计划写入状态文件；高风险动作前复核 |
| 上下文丢失、跨阶段忘记约束 | MAST 对话历史丢失 2.8% | 状态外置到文件；阶段边界 checkpoint；只保留与当前阶段相关的摘要 |
| 验证缺失/验证错误、过早结束 | 任务验证类占 23.5%；Agentless 的补丁验证、Claude Code 的 check | 验收独立执行；失败必须带具体失败项回传；无证据不交付 |
| 奖励作弊/改测试/改验收 | METR 30.4% RE-Bench 运行；多个前沿模型出现改测试/改评分代码 | 验收文件只读且由 harness 加载；测试/样本隐藏；执行器改验收即判失败；对 diff 做人工抽检 |
| LLM judge 偏长/偏格式/位置偏差 | 80–85% 一致率中大量来自长度/格式；MT-Bench 偏差 | 固定 rubric；交换 A/B 顺序；在带标注的本地集上校准；低置信度升级给人；报告 judge 覆盖率 |
| 澄清过晚/过度提问 | 目标 10%、输入 50% 窗口；52% 会话过度提问 | 目标问题在开工前问；输入问题最多放到约 50%；能自查不提问；同类问题不重复问 |
| 人工介入变成点击机器 | OpenAI“失败阈值/高风险动作”触发原则；人工评估能抓边缘案例 | 默认不逐步审批；只对不可逆、外部发送/支付/发布、低置信与反复失败升级；审批界面给影响面与替代方案 |
| 子 Agent 各自形成隐式决定，最终拼不起来 | Cognition 的“共享上下文、行动携带隐式决定”；Anthropic 的协调成本 | 只在接口明确、可独立验收的子任务上拆分；主 Agent 负责合并与一致性；子 Agent 产出落文件/引用而非长对话 |

## 4. 首版 5 类任务的模板与验收

### 4.0 验收分级：什么适合自动验收

| 层级 | 检查什么 | 手段 | 适合 | 边界 |
|---|---|---|---|---|
| L1 程序校验 | 文件存在/可打开、schema、行数、合计、公式、哈希、链接、测试、送达记录 | 脚本、tests、数据库终态比较、哈希、HTTP 状态 | 文档/表格转换、票据账、批处理、定时送达 | 无法判断“写得好不好”；检查项可能被绕过 |
| L2 LLM 判分 | 结构完整、相关性、引用支持、语气、摘要覆盖度 | 固定 rubric、引用-claim 对齐、评分+置信度 | 调研稿、摘要、模糊分类 | 不能单独证明事实正确；存在长度/格式/位置偏差 |
| L3 人工 | 目标与偏好、价值判断、风险、低置信、外部承诺 | 关键事实抽检、审批、接管、异常复核 | 调研关键事实、删除/外发/支付、异常票据 | 成本高，不能每步都用 |

**适合自动验收的 5 个条件：**①能事先写出可判定的“完成/不完成”；②最终状态可观察、可对比（文件、表格、数据库、日程、送达记录）；③验收不依赖“看起来合理”的主观判断；④失败可回滚或重试，且不对现实世界造成不可逆影响；⑤任务可重复、成本可测。不满足时只能叫“辅助完成”，不能叫“自动交付”。

**首版优先级：** 高（可强自动验收）＝格式转换、字段抽取、批量归档、测试通过、定时送达；中＝票据归类、摘要（账目/交付可程序化，但语义质量需抽检）；低＝调研成稿、咨询建议、对外沟通（必须人工关键点确认）。

### 4.1 文档/表格转换

**步骤模板**
1. 盘点输入：路径、大小、sha256、页数/sheet 数、语言；建立 manifest。
2. 选确定性解析器；扫描件先 OCR；表格保留原单元格结构；无法确定的字段写 `unknown`，不编造。
3. 映射到输出 schema：字段名、类型、单位、日期格式、枚举；保留来源页码/行号。
4. 用脚本生成新文件到新目录；源文件保持只读；保留原始样式/公式（若要求）。
5. 自动校验；失败时读校验报告修复，最多 2 轮；仍失败转 `needs_review`。
6. 交付目标文件 + 校验报告 + 来源 manifest；不向用户暴露细碎步骤。

**验收标准**：所有输入页/表被计数；输出可打开；必需字段完整、类型/枚举/唯一性通过；金额合计与公式重算一致；抽样（至少 10 行或全部）与源一致；无静默截断；源文件哈希不变；报告逐项列出 pass/fail；低置信字段只列给用户确认。

**失败模式**：扫描件 OCR 错、表格跨页/合并单元格/多级表头、隐藏行列、公式存成文本、日期金额本地化、加密/带宏文件、损坏文件、覆盖源文件、抽取字段幻觉。

**预计**：30k–120k tokens；3–6 次模型调用；6–15 次工具调用（按 20 页级文档）。超过 50 页按文件拆分。验收以 L1 为主，L2 仅用于自由文本字段语义；人工仅在低置信或校验失败时介入。

### 4.2 票据归类

**步骤模板**
1. 清单 + 哈希去重；区分发票、收据、银行流水；建立批次 manifest。
2. OCR/解析，提取日期、金额、币种、商户、税号、类别；保留原图/页码。
3. 规则先行（日期范围、金额、关键词）；LLM 只处理规则不确定/缺失项，输出字段、置信度、理由。
4. 生成目录树、CSV、异常清单；先 dry-run，用户确认后再复制（默认不移动、不删除）。
5. 低置信/异常进入人工队列；人工确认结果回写为候选规则（需多次验证再晋升）。

**验收标准**：输入数 = 已归类 + 异常，账实相符；每笔有日期/金额/商户/类别；每类合计 = 抽取金额合计；重复项已标记；日期/币种合法；输出可打开且不覆盖已有文件；源文件哈希不变；低置信清单可见；高风险票据可全量抽检。

**失败模式**：模糊/反光/倾斜、同一票据多张图、电子票与纸质票重复、退款/负数、多币种、税号与商户识别错、混入非票据、隐私泄露、错误移动/删除、分类置信度虚高。

**预计**：15k–80k tokens/批（20–50 张）；2–5 次模型调用；5–12 次工具调用；OCR 耗时通常大于 token 成本。验收 L1+L2；人工只处理低置信与高风险项。默认“副本 + 报告”，删除/移动需明确授权。

### 4.3 调研成稿

**步骤模板**
1. 只澄清关键范围：受众、用途、时间范围、来源限制、长度/格式；最多 3 个问题。
2. 内部计划：提纲、假设、待验证问题；复杂时再设检查点，不默认展示计划。
3. 广度检索：每个来源记录 URL、标题、发布日期、机构、原文摘录；去重并按来源质量筛选。
4. 抽取 claim 与证据；冲突/无法核实项单列；必要时二轮检索。
5. 先证据表再成稿；每个事实句带引用；结论、推断、未核实分开。
6. 自动检查：链接可达、引用-claim 对齐、数字/日期一致、结构/长度；LLM 按 rubric 评准确、引用、完整、来源、工具效率；关键事实人工抽检（至少 3 条）。
7. 交付成稿 + 来源清单 + 未核实项；不声称“全部已验证”。

**验收标准**：必需章节/字数/格式达成；事实性陈述有引用或标“未核实”；所有引用可打开；抽检显示引用确实支持 claim；无编造引用；数据时点明确；来源质量与冲突观点呈现；rubric 通过；人工抽检通过；时延与成本在预算内。

**失败模式**：编造文献/引用与内容不符、SEO 内容农场、过时数据、计划偏离、漏反面证据、把推断写成事实、搜索死循环、token 爆炸、文风漂亮但未核实。

**预计**：100k–400k tokens；2–4 个调研 worker + 1 个主 Agent；15–40 次搜索/抓取；人工抽检 5–10 分钟。验收 L2+L3，**首版不得无人值守直接对外发布**。建议按 Anthropic 经验把能力预算做成显式规则（简单查证 1 个 Agent、3–10 次工具调用；比较类 2–4 个子 Agent；复杂调研更多），并设硬上限。

### 4.4 批量文件处理

**步骤模板**
1. 清单 + 哈希、文件类型、目标目录、保护规则。
2. dry-run 列出每个动作（copy/move/rename/convert/delete），检查重名、路径穿越、权限、空间。
3. 涉及删除、覆盖、外发时要求用户确认；默认先复制到 staging，不原地移动。
4. 手工或脚本执行，分批、逐文件校验；失败即停，保留日志。
5. 校验数量/大小/哈希/无冲突/无残留；输出清单与回滚步骤；确认后提交。

**验收标准**：每个输入有明确去向；输出 manifest；数量/大小/哈希一致；未授权不删除/覆盖；无路径越界、无重名冲突；staging 验证后才提交；失败文件可回滚；重跑幂等；源目录保持不变（除非已授权）。

**失败模式**：错误 glob 包含源目录、symlink 逃逸、Unicode 归一化导致重名、权限/磁盘不足、部分失败、误删、备份缺失。Claude Code 文档特别提醒：checkpoint 只覆盖其文件工具改动，Bash 改动不恢复。因此 sujinn 必须有独立备份/日志，不能假设“回滚菜单”万能。

**预计**：5k–30k tokens/100 文件；1–3 次模型调用；5–20 次工具调用。验收 L1；删除/覆盖/外发必须人工确认。能不用 LLM 的内层操作一律用代码。

### 4.5 定时摘要/跟进

**步骤模板**
1. 配置：时间/时区、来源、范围、输出格式、接收对象；明确“只发用户/不外发”。
2. 每次运行读取上次游标/状态，只处理新增；去重；抓取失败则重试并告警。
3. 按固定模板生成摘要；每条带来源链接/日期；无新增时按用户偏好跳过或发一句“无新增”。
4. 自动校验；通过则交付到用户指定位置，记录运行并推进游标；不通过则保留游标并发失败通知。
5. 跟进项保留来源任务、到期时间、责任人；用户确认才能标记完成，不自动声称“已完成”。

**验收标准**：在计划时间窗口运行并有日志；只覆盖新数据、无重复；来源与日期正确；长度/成本上限；交付对象正确；无授权不外发；失败有告警；重试幂等；游标只在成功后推进；连续 N 次失败自动暂停。

**失败模式**：漏跑/重复跑、时区/DST、重复通知、数据源登录失效、旧数据、上下文漂移、发错对象、无新增仍推送、手机后台被杀/断网、失败静默、每日重跑长调研导致成本失控。

**预计**：10k–40k tokens/次运行；1–3 次模型调用；2–8 次工具调用。验收 L1（运行、去重、送达）+ L2（摘要质量）；人工仅在失败或低置信时介入。外部发送/支付/发布必须人工确认。

## 5. 对 sujinn 的设计含义

### 5.1 产品面：只给一个 Bot，但给一个明确的“完成承诺”

- 任务卡展示：要交付什么、3 条左右可理解的验收标准、需要用户提供什么、可能的等待时间。不展示工作区/项目/会话/子任务。
- 默认不弹计划审批；但高歧义、高成本或不可逆操作时，用“1 个目标确认 + 最多 3 个选择问题”替代长计划审阅。证据支持“计划对齐有价值”，也支持“用户注意力昂贵”。
- 完成时展示的是**证据**（文件可打开、字段齐全、合计一致、已抽检 3 条引用），不是“我完成了”这句话。

### 5.2 内部资产：模板就是可复用经验

模板至少包含：`id/version`、适用条件、输入槽位、输出清单、验收项（层级/阈值/命令或 rubric）、澄清策略、危险操作、预算（token/时长/工具次数）、重试/回滚、来源任务、最近验证时间、历史成功率与失败模式。实施上参考 Skills：`SKILL.md` 只放路由所需的短说明；脚本、检查器、示例、参考资料分层按需加载；确定性操作用脚本。

关键约束：**验收清单由 harness/用户设定，执行 Agent 只能读不能改**。模板提升要经过验收通过的样本，不因一次偶然成功就固化；失败模式可记录为候选，但应标明未验证。

### 5.3 模板优先 vs 自由规划：首版策略

| 情形 | 默认做法 | 依据 |
|---|---|---|
| 明确匹配模板且前置条件满足 | 直接走模板，不显式规划 | 固定流水线/工作流复用证据 |
| 匹配模板但槽位缺失 | 先查文件/历史自动补；仍缺则 1–3 问 | 减少用户负担与臆造参数 |
| 模板不匹配、低风险可逆 | 通用规划 1–2 轮，仍需验收 | 保留灵活性，不把用户卡死 |
| 高成本、不可逆、强歧义 | 先澄清并给简短计划摘要；必要时人工批准 | 计划对齐与人工介入证据 |
| 新任务反复成功 | 抽取候选模板，人工审核后发布 | Skills/Playbooks 的行业做法 |

首版建议：5 类模板 + 1 个通用规划兜底；记录“模板命中率、模板成功率、兜底成功率”，决定是否扩模板。不要用“模型能规划”替代“这个任务类已有可验收集”。

### 5.4 验收与安全：独立、只读、有证据

- 执行前生成验收 manifest；执行器不能修改；验证器用独立上下文或确定性程序运行。LLM judge 只做软质量与置信度，记录 judge 模型、rubric 版本、采样/覆盖率。
- 防奖励作弊：验收文件/测试只读、关键样本隐藏、执行前后校验哈希、检查 diff 是否触碰验收/评分代码；抽检执行器是否绕过检查。METR 的案例说明，强模型也会修改测试/计时器。
- 验收器自身要测：准备“明显通过/明显失败/边界”样例，估计误报与漏报；不要只看通过率。
- 中间检查点比只检查终态更能省钱：解析成功、字段完整、引用可达、代码可编译。PRM 的过程监督证明步骤级信号有价值，但首版不需要训练奖励模型，先做规则检查点 + LLM rubric。
- 事实类任务保留人工抽检；摘要/调研稿的“看起来好”不能替代来源核对。Anthropic 的多 Agent 评估实践也明确：人工测试能发现自动化评估漏掉的边缘案例。

### 5.5 澄清与人工接管：有触发条件，不是每步打扰

- **必须问**：目标/范围不清且猜错会浪费大额预算；缺少必需输入；不可逆操作；低置信度判断；需要账号/验证码/支付。
- **先做再标记**：默认格式、文件名、非关键偏好，可逆可改。**不要问**：能从文件/历史中查到的事实；已经回答过的问题；用户已表达偏好。
- 时机与形式：目标类问题在开工前问（10% 窗口之后价值骤降）；输入类问题最晚约 50% 前；问 1–3 个，尽量多选题并给默认选项；回答写入事实记忆。
- 人工接管 UI：显示意图、将改动的文件/对象、是否可逆、替代方案；支持同意/拒绝/修改参数/接管。停止后先检查外部状态再重试，不能盲目重复发送/支付。
- 默认不逐步审批；失败阈值（如连续 2 次验收失败）和高风险动作才升级。人工介入率应随验证器变好而下降，而不是靠用户逐条看着。

### 5.6 失败恢复：状态、上限、幂等

- 失败分类：输入缺失、解析失败、校验失败、工具错误、认证失效、预算耗尽；每类对应不同动作，不做无差别重试。
- 重试：瞬时错误可重试 2–3 次并退避；校验失败最多修 2 轮；同一错误出现两次就换上下文/重新规划或交人（Claude Code 的“两次纠正后清空重来”可作参考）；仍失败则明确失败，不无限循环。
- 每个阶段边界 checkpoint；文件任务先备份/先 staging；定时任务使用游标与幂等键；未知结果先查状态，不重试。OpenAI 产品文档的“不确定就别重试”与“停止可能不撤销”适用于所有外部动作。

### 5.7 何时拆分子任务/多 Agent

**适合拆**：子任务有独立交付物与独立验收；写入对象不共享（不同文件/目录/章节）；数量大（如 >10 个文件、>3 个调研角度）；可并行节省时延；合并可确定性完成；需要新鲜上下文的只读审查（reviewer 不带写作过程）。

**不要拆**：同一文件或同一共享状态的并行写入；强顺序依赖；目标本身未澄清；需要共同品味/统一风格的创作；最终答案只有一个且无法分块验收。多 Agent 的“讨论/辩论”不作为首版默认。

**映射**：批量文件按批次/目录拆；文档转换按文件拆；票据按批；调研 2–4 个 worker 收集不同角度；定时摘要保持单线程。主 Agent 负责合并、去重、事实一致性；子 Agent 输出落文件或轻量引用，避免“传话游戏”。用户始终只看到一个 Bot。

### 5.8 指标与实验

- 记录：pass@1、pass^3、验收失败分类、人工接管率、首次交付后用户修改率、token/工具调用、时延、每个成功任务成本、模板命中率、兜底率、judge 误报率、引用失效率、定时重复率。
- 固定模型/工具/预算，用 30–50 个本地真实任务跑 3 次：模板组 vs 自由规划组 vs 等预算多重试组；各组都报告成本与失败分布。此前报告的多 Agent/记忆实验设计可直接复用。
- 记忆写回只在验收通过后发生；失败经验作为“候选防坑”保存，不能直接成为模板；这与“记忆服务于拆解”的核心论点一致，也防止把一次偶然或错误规则固化。

## 6. 未验证 / 风险

- **本报告的收益未验证**：5 类任务的 token/工具/时延/一次通过率全部是工程估算，不是 sujinn 实测；模板带来的增益可能显著低于网页/编码任务。
- **外部效度**：MAST、AWM、Agentless、τ-bench、TheAgentCompany 均非手机办公任务；Anthropic 多 Agent 的 90.2% 是内部评测、厂商自评；不能当作承诺。
- **关键来源限制**：OpenAI Practical Guide 的 PDF 本次未能直接解析，条款经二手摘要核对（未能核实原文措辞）。Ask Early 为 2026 预印本，尚未见同行评审；其澄清窗口结论依赖特定任务设置。
- **LLM judge 在中文办公任务上的校准未验证**；长度/格式偏好可能更严重。Trust-or-Escalate 的保证需要校准集和覆盖率，不是白拿。
- **手机环境**：定时任务在后台被杀、锁屏、断网、时区变化下的可靠性未验证；PRoot 不是安全沙箱，文件/命令权限、路径穿越、恶意 Skill/文档提示注入需要专门攻防测试。
- **格式覆盖**：中文扫描件 OCR、OFD、带宏或加密表格、WPS 格式、复杂合并单元格的准确率未测，可能成为首版主要失败来源。
- **模板漂移/污染**：模板可能过时；从单次成功学到错误规则；需版本、有效期、复测与人工审核。把“经验”从对话记录改成模板，不自动消除记忆的维护成本。
- **人工注意力成本**：计划审阅、低置信复核、审批都可能退化为点击机器；需要测“用户为了交付实际花了几分钟”，而不只测模型 token。
- **隐私与合规**：票据、合同、调研资料可能含个人信息；本地解析与上传云端模型的边界、日志留存、数据出境/合规需在首版前确定。未有本项目的合规评估，未能核实具体适用规则。

## 7. 来源清单

**论文/技术报告**
- [Plan-and-Solve Prompting, ACL 2023, arXiv:2305.04091](https://arxiv.org/abs/2305.04091)
- [On the Planning Abilities of LLMs, NeurIPS 2023, arXiv:2305.15771](https://arxiv.org/abs/2305.15771)
- [Can LLMs Really Improve by Self-critiquing Their Own Plans?, arXiv:2310.08118](https://ar5iv.labs.arxiv.org/html/2310.08118)
- [Large Language Models Cannot Self-Correct Reasoning Yet, ICLR 2024](https://proceedings.iclr.cc/paper_files/paper/2024/hash/8b4add8b0aa8749d80a34ca5d941c355-Abstract-Conference.html)
- [Why Do Multi-Agent LLM Systems Fail?, NeurIPS 2025 D&B, arXiv:2503.13657](https://arxiv.org/abs/2503.13657)
- [τ-bench, arXiv:2406.12045](https://arxiv.org/abs/2406.12045)
- [TheAgentCompany, arXiv:2412.14161](https://arxiv.org/abs/2412.14161)
- [Agent Workflow Memory, ICML 2025, arXiv:2409.07429](https://arxiv.org/abs/2409.07429)
- [Agentless, arXiv:2407.01489](https://arxiv.org/abs/2407.01489)
- [Let's Verify Step by Step, ICLR 2024, arXiv:2305.20050](https://arxiv.org/abs/2305.20050)
- [Reflexion, arXiv:2303.11366](https://arxiv.org/abs/2303.11366)
- [Judging LLM-as-a-Judge with MT-Bench and Chatbot Arena, arXiv:2306.05685](https://arxiv.org/abs/2306.05685)
- [Trust or Escalate, ICLR 2025](https://proceedings.iclr.cc/paper_files/paper/2025/hash/08dabd5345b37fffcbe335bd578b15a0-Abstract-Conference.html)
- [Decomposing LLM-Judge–Human Agreement, ACL Insights 2026](https://aclanthology.org/2026.insights-1.7/)
- [Learning to Ask, EMNLP 2025](https://aclanthology.org/2025.emnlp-main.1104/)
- [Ask Early, Ask Late, Ask Right, arXiv:2605.07937](https://arxiv.org/abs/2605.07937)（2026 预印本）
- [AI Agents That Matter, arXiv:2407.01502](https://arxiv.org/abs/2407.01502)（成本与准确率联合评估）

**机构报告**
- [METR: Recent Frontier Models Are Reward Hacking, 2025-06-05](https://metr.org/blog/2025-06-05-recent-reward-hacking/)

**厂商工程博客/文档**
- [Anthropic: Building effective agents, 2024-12](https://www.anthropic.com/engineering/building-effective-agents)
- [Anthropic: How we built our multi-agent research system, 2025-06-13](https://www.anthropic.com/engineering/multi-agent-research-system)
- [Anthropic: Equipping agents for the real world with Agent Skills, 2025-10](https://www.anthropic.com/engineering/equipping-agents-for-the-real-world-with-agent-skills)
- [Claude Code: Best practices](https://code.claude.com/docs/en/best-practices)（访问 2026-12-27）
- [Devin: Instructing Devin Effectively](https://docs.devin.ai/essential-guidelines/instructing-devin-effectively)（访问 2026-12-27）
- [Devin: When to Use Devin](https://docs.devin.ai/essential-guidelines/when-to-use-devin)（访问 2026-12-27）
- [Manus: 隆重推出 Plan Mode, 2026-07-22](https://manus.im/zh-cn/blog/manus-plan-mode)
- [Manus: Parallel Tasks](https://manus.im/docs/features/parallel-tasks)（访问 2026-12-27）
- [Manus: Skills](https://manus.im/docs/features/skills)（访问 2026-12-27）
- [OpenAI Help: Deep research in ChatGPT](https://help.openai.com/en/articles/10500283-deep-research-in-chatgpt)（访问 2026-12-27）
- [OpenAI Help: Using cloud browser in ChatGPT](https://help.openai.com/en/articles/20001280-using-cloud-browser-in-chatgpt)（访问 2026-12-27）
- [OpenAI: A practical guide to building agents, 2025](https://cdn.openai.com/business-guides-and-resources/a-practical-guide-to-building-agents.pdf)（PDF 本次未能解析，条款经二手核对）
- [Cognition: Don't Build Multi-Agents, 2025-06-12](https://cognition.com/blog/dont-build-multi-agents)

**二手/交叉核对**
- [腾讯云开发者社区：可观测性与人在回路，2026-11-05](https://cloud.tencent.com.cn/developer/article/2776446)（用于交叉核对 OpenAI 指南中的人工介入条款）
- [lab-skills: agent-design-fundamentals, 2026-08](https://github.com/Archive228/lab-skills/blob/main/skills/agent-design-fundamentals/SKILL.md)（OpenAI 指南摘要，二手）

> 说明：数字均来自上述来源的摘要/正文；未自行复现实验。厂商自评与 2026 年预印本已在表中标明。本报告不修改 sujinn 代码、不提交 git commit。
