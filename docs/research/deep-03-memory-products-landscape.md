# 深度调研 03：记忆/技能的产品与技术现状（2025–2026）

> 调研日期：2026-12-27（Asia/Shanghai）。只读调研，未改 sujinn 代码。
> 主题：主流记忆产品与编程/通用 Agent 的记忆、技能功能，核对厂商宣称与第三方证据，提炼 sujinn 可用的模式和要避开的坑。
> 上游文档：`docs/research/bot-memory-task.md`（以下简称《上游》）。《上游》已论证「经验复用 → 任务成功率/成本」的证据与反面证据；本文补产品形态、架构、价格、采用量与生命周期设计，不重复其论证。
> 证据强度：**A**＝可复核的一手事实（论文、官方文档、定价页、仓库 API、GitHub 数据）；**B**＝厂商/机构自报效果或采用量；**C**＝二手转引、相互冲突或未能核实。

## 0. 结论速览

1. **「可复用经验」正在收敛为文件化技能，而不是记忆库里的自然语言聊天摘要。** 证据：Devin 把 Knowledge/Playbooks 迁往 Skills [S31]；Zep 2026-11 推出从“外部验证过的执行轨迹”编译 SKILL.md 的 Agent Skills [S11]；Cursor 删除对话 Memories、改为显式 Rules [S32]；Anthropic Agent Skills 已获 70+ 平台接入、自称 100 万技能/近 2.8 亿次安装 [S24]。这些技能的实质是把一次验证过的“拆解”固化为可检索的步骤、检查点和脚本；但“技能让拆解更好/更快”目前只有厂商的任务成功率与 token 自报，未见独立因果实验。**强度：A（形态）/B（效果）。**
2. **生产级自动记忆几乎都带约束：引用、验证、TTL、投票/审批、范围限制，而不是“聊完就固化”。** Copilot Memory 用引用、投票、90 天过期（7–180 天可配）和密钥/注入过滤 [S30]；Zep Agent Skills 只接受由工具或评测确认的运行结果 [S11]；Manus 的 Project 学习必须人工批准 [S35]；Claude Code 自动记忆只限偏好、纠正、项目背景、参考位置，流程知识明确放到 Skills [S22]。**强度：A（机制）/B（是否带来收益）。**
3. **厂商效果数字不能直接用于选型或承诺。** Mem0 论文同时显示 full-context 72.90% 高于 Mem0 的 66.88%（第三方审计按其公开 harness 核对）[S6]；Zep 自己的复测分数从 84% 修正为 75.14% ± 0.17 [S8]；Letta 自测“文件+grep”74.0% 高于 Mem0 的 68.5%，同时自承“记忆基准未必有意义” [S13]；Cognee 自测只有 24 道 HotPotQA 题 [S17]；独立 LoCoMo 对比显示换 embedder、换裁判/版本/查询集/seed 就会改排名 [S40]。**强度：高（反证）/C（单一基准外推）。**
4. **头部 C 端“记忆”目前主要卖个性化与上下文延续，不是任务经验。** ChatGPT 是已存记忆 + 参考聊天历史 [S25][S26]；Claude 是项目级记忆 + 用户偏好 [S21]；Gemini Personal Intelligence 是从 Gmail/Photos/YouTube/Search 即时找线索并给来源 [S28]；Claude Code 把流程知识放进 Skills [S22]。因此《上游》的“唯一目的是复用经验”是**产品取舍**，不是行业已证实的事实。**强度：B。**
5. **对 sujinn 最匹配的是“文件优先 + 按需加载 + 可重建索引”，不是先上图数据库/向量数据库。** Letta Code 把上下文放进本地文件系统并做 git 版本化 [S13]；Claude Code、Codex、Manus、Devin 都用显式文件或 Skills 承载可复用知识 [S22][S36][S35][S31]；Letta 的文件检索基线甚至高于其对手的公开分数 [S13]。**强度：B（形态）/待本地验证（效果）。**
6. **托管记忆对消费级产品太贵，且独立记忆厂商在向 Skills/上下文层/Agent harness 迁移。** Mem0 Pro 249 美元/月、Zep Flex 125 美元/月、Cognee Premium 99 美元/月 [S3][S10][S18]；Letta 转以 Letta Code 为主产品 [S13]，Zep 推 Agent Skills [S11]，Devin 从 Knowledge/Playbooks 迁 Skills [S31]。**强度：A（价格与产品动作）/B（商业判断）。**
7. **sujinn 的硬约束：无验证器不进入 active；聊天记录不自动变经验；记忆 token 计入任务预算；一切“有记忆更好”的结论必须与“等预算多重试”对照（《上游》§4）。** 这既符合头部产品的生产经验，也避免把一次偶然成功固化为永久规则。**强度：B/C（控制模式）/需本地实验。**

## 1. 范围与方法

- **问题**：记忆/技能产品在 2025–2026 的实际形态、写入/检索/遗忘/验证机制、定价与采用量；厂商数字与第三方证据的差异；对 sujinn（手机内 Ubuntu/PRoot、单主 Bot、任务导向）的设计含义。
- **覆盖对象**：Mem0、Letta/MemGPT、Zep/Graphiti、Cognee、LangMem；Claude 记忆与 Agent Skills、ChatGPT 记忆、Gemini Personal Intelligence、GitHub Copilot Memory、Devin Knowledge/Playbooks/Skills、Cursor Rules、Manus 的上下文工程与 Project 学习、OpenAI Codex AGENTS.md；以及开源仓库与公开评测（LoCoMo、LongMemEval、MemoryAgentBench 等）。
- **方法**：检索以一手来源优先——官方文档、定价页、GitHub 仓库/Issue、厂商研究论文；用独立审计与第三方数据交叉核对。检索量：12 次 web_search（46 组查询），约 60 次 web_fetch（含 403/404/超时与重复），最终引用 40 余个来源。所有“当前”数据以 2026-12-27 抓取为准；GitHub star/PyPI 下载为当日快照。
- **Manus「Lessons」说明**：检索未发现独立名为 Lessons 的记忆功能；本报告按 Manus 官方《Context Engineering…Lessons》与 2026-05 的 “Projects That Learn From Every Task” 处理 [S34][S35]。
- **不做的事**：没有账号级实测，未复现任何厂商 benchmark；未覆盖中文大模型 App 的记忆实现；未验证任何记忆功能在手机 PRoot 的延迟/耗电。
- **限制**：产品记忆的“质量”“使用率”几乎没有公开数据；厂商自报结果、LLM 裁判和基准版本变化都会改变结论；本文标注“未能核实”的条目不应进入 sujinn 的产品承诺。

## 2. 关键事实与数据

### 2.1 记忆基础设施（开源 + 托管）

| 产品 | 形态与架构 | 结果 / 规模 | 来源与日期 | 证据 |
| --- | --- | --- | --- | --- |
| Mem0 | 开源 + 托管；LLM 抽取→合并/更新→向量库；可选图记忆（Mem0g）；平台 V3 改为单次抽取、只增不改（ADD-only）、内建图、多信号检索 [S2] | 论文称对 OpenAI Memory +26%（LLM-as-judge）、对 full-context p95 延迟 -91%、token -90%；图记忆整体约 +2% [S1]。独立审计：同文 full-context 72.90% > Mem0 66.88%，对抗类被剔除、裁判提示“宽松” [S6]。71,030★、PyPI 2.41M/30 天 [S20]；2025-10 累计融资 2,400 万美元 [S4][S5] | 2025-04 论文；2026-10 算法文档；2026-12-27 仓库数据 | A（论文/仓库）+ B（效果） |
| Letta（原 MemGPT） | MemGPT：核心记忆块（agent 可改）+ 归档 + 回忆；状态化 Agent；2026 年 Letta Code 把上下文放本地文件系统、git 版本化、按需读取（Context Repositories）[S12][S13][S16] | 自测“整段历史存文件 + grep/搜索”跑 LoCoMo 74.0%（gpt-4o-mini）对 Mem0 68.5%；Letta 自承记忆基准未必有意义 [S13]。25,836★；`letta` PyPI 仅 8.4k/30 天，但 Letta Code 的 npm 为 29.4 万/30 天、4,083★；2024-09 种子轮 1,000 万美元 [S14][S20] | 2025-08/2026-02 博客；2026-12-27 数据 | A（机制）/B（自测效果） |
| Zep / Graphiti | Graphiti 时序知识图：episode→实体/事实/社区；双时间（valid_at/invalid_at）、矛盾边失效、按时间查询；向量+BM25+图混合检索 [S7][S9] | DMR 94.8% vs MemGPT 93.4%（+1.4pp）；LongMemEval 自报最高 +18.5%、延迟 -90% [S7]。Graphiti 33,958★、1.19M/30 天 [S20]。2026-11 推出 Agent Skills [S11]；Zep 定价 Flex 125 美元/月 [S10] | 2025-01 论文；2026-11 Skills；2026-12-27 数据 | A（架构/定价）/B（效果） |
| Cognee | ECL 管线（add/cognify/memify）；图+向量+关系库三存储；默认 SQLite+LanceDB+Ladybug 可嵌入式运行；14 种检索模式；session/permanent 两层 [S17] | 自称 100 万+ pipeline/月、70+ 公司（2026-02 博客），但当前定价页写 “Trusted by 500+ companies” [S17][S18]；34,213★、187k PyPI/30 天 [S20]；自测为 24 道 HotPotQA 题 ×45 次运行 [S17]；2026 种子轮 750 万美元 [S17] | 2026-02 博客（2026-09 更新）；2026-12-27 数据 | A（架构）/B（规模与效果，数字冲突） |
| LangMem | 语义/情景/程序性记忆三类；hot-path 记忆工具 + 后台 memory manager；可优化 prompt；存储无关，原生接 LangGraph；无内置验证器 [S19] | MIT；1,832★、PyPI 91 万/30 天 [S20]；未公布生产使用数或效果评测 | 2026-12-14 仓库；2026-12-27 数据 | A（机制/许可）/C（采用仅下载代理） |

### 2.2 助手与编程 Agent 的记忆/技能功能

| 产品 | 形态与机制 | 结果 / 规模 | 来源与日期 | 证据 |
| --- | --- | --- | --- | --- |
| Claude 记忆 | 项目级独立记忆；可查看/编辑；隐身聊天不写入；可选；Enterprise 管理员可整体禁用 | Team/Enterprise 2025-09-11 上线，Pro/Max 2025-10-23 扩展；未公布采用或质量数据 [S21] | 2025-09/10 官方文章 | A（机制）/C（采用未公开） |
| Claude Agent Skills | 文件夹 + SKILL.md + 脚本/参考资料；三级渐进披露：启动只加载每个 skill 的 name/description，命中再读正文，再按需读附加文件；可执行脚本 [S23] | 2025-10 发布；2025-12 成为开放标准；2026-10 捐给 AAIF；70+ 平台、100 万技能、近 2.8 亿次安装（平台方自报）[S23][S24] | 2025-10/12，2026-10 | A（格式/文档）/B（采用量） |
| ChatGPT 记忆 | “已存记忆”+“参考聊天历史”两层；记忆摘要、来源（Sources）可见/可改；可使用 Library/Space 文件、已连接 Gmail；临时聊天不写入；关闭参考聊天历史后 30 天内删除相关派生记忆 | 2024-02 首次上线；2025-04-10 扩到参考聊天历史；2026-05 增加 memory sources 与更快的跨聊天检索；按计划/地区可用，未公布记忆使用率 [S25][S26][S27] | 2024-02 至 2026-12 | A（机制）/C（效果/采用未公开） |
| Gemini Personal Intelligence | 不是自建记忆库，而是按需跨 Gmail、Photos、YouTube、Search 检索与综合；按应用选择授权；给出来源/解释；用户可在对话中纠正 | 2026-01-15 美国 beta，付费订阅用户先（二手报道称 AI Pro/Ultra）；2026-12 又加入“用搜索历史做个性化（实验性）”[S28][S29] | 2026-01/12 官方博客与 release notes | A（机制）/C（效果/采用未公开） |
| GitHub Copilot Memory | 仓库级事实（团队共享）+ 个人偏好；Agent 自动捕获；带引用；使用前按当前分支判断是否仍准确；自动投票强化/降权；默认 90 天过期（仓库事实可配 7–180 天），**读取不续期，验证成功才续期**；过滤密钥、拒绝可疑注入；设置页不能直接编辑单条 [S30] | 2025-12 Pro/Pro+ 预览；2026-01 扩至全部付费计划；2026-03 Pro/Pro+ 默认开启；无效果/采用数字 [S30] | 2025-12 至 2026-12 | A（机制）/B（采用状态）/C（效果） |
| Devin（Cognition） | Knowledge：从 README/文件自动生成、按 trigger 检索、会话中显示 Accessed Knowledge；2026 起 Knowledge 被弃用并迁到 Plugins/Skills；Playbooks 也在迁往 Skills，2026-10-24 后新建且无 playbook 的账户调用旧 API 返回 410 [S31] | 无公开效果/采用数字；产品路线明确转向 Skills | 2026 文档与迁移指南 | A（路线） |
| Cursor | 2025-06 上线 Memories（按项目、个人，从对话记事实）；2025-11 在 2.1.x **移除**，官方论坛员工建议导出为 `.mdc` 后放入 Rules；之后只有显式 Rules [S32][S33] | 无效果数字；这是一次公开的“自动聊天记忆 → 显式规则”回退 | 2025-06/11 | A（变更事实）/C（论坛回复） |
| Manus | Context engineering：KV-cache 优先、工具用 mask 不删、文件系统当外部记忆、用 todo 复述目标、保留失败轨迹；2026-05 Project 可从任务中提议更新 instructions/files/skills，但必须批准 [S34][S35] | 未找到独立 “Lessons” 记忆功能；无公开效果数字 | 2025-07/2026-05 | A（机制）/B（效果未公开） |
| OpenAI Codex AGENTS.md | 显式指令链：`~/.codex/AGENTS.md` + 仓库根到 cwd 逐层；`AGENTS.override.md` 优先；越深越后、覆盖前者；默认合并上限 32 KiB；指令作为 user-role 消息注入 [S36] | 30+ Agent、60,000+ 开源仓库使用（二手统计）；Claude Code v2.1.277 起也可直接读 AGENTS.md [S22][S37] | 2026-12 文档；二手 2026-06/11 | A（机制）/C（采用量） |
| Claude Code 记忆 | CLAUDE.md（人写，项目/用户/组织级）+ auto memory（Claude 写；类型限 user/feedback/project/reference；`MEMORY.md` 索引常驻前 200 行或 25KB，topic 文件按需读；跳过能从代码推出的内容）[S22] | 自动记忆本地默认开；文档明确它是“上下文不是强制配置”，硬约束用 hook；多步流程放 Skills；无效果数字 [S22] | 2026-12 文档 | A（机制） |

### 2.3 定价（官方页，2026-12-27）

| 产品 | 免费/入门 | 主要付费 | 备注 |
| --- | --- | --- | --- |
| Mem0 | Hobby 免费：10k add/月、1k retrieval/月、1 项目 | Starter 19 美元/月；Pro 249 美元/月（500k add、50k retrieval、图记忆、Dream 记忆整理）；Enterprise 定制 [S3] | 对消费者 30–100 元/月不可行；适合 B 端/开发者 |
| Zep | 免费 10k credits/月 | Flex 125 美元/月（50k credits，5 项目）；Flex Plus 375 美元/月；Enterprise 定制 [S10] | 检索/存储/用户不计费；Agent Skills 免费至 2027-01-04 |
| Letta | 免费，自带 API key，3 个状态化 Agent、记忆仓库 5 MiB | Pro 20 美元/月（含 20 美元额度、20 个 Agent、记忆仓库 50 MiB）；Teams Pro 20 美元/席位 [S12] | Letta Code 开源，可本地跑 |
| Cognee | Standard 0 美元/月，含 10 美元启动额度，之后 0.10 美元/1M tokens | Premium 99 美元/月；Business 499 美元/月；Enterprise BYOC [S18] | 开源 SDK Apache-2.0；自托管免费 |
| LangMem | 开源 MIT，无托管定价 | — | 存储/调用费用由用户承担 [S19] |
| 助手内置记忆 | Claude / ChatGPT / Gemini / Copilot 的记忆包含在订阅中 | Copilot 记忆的 token 计入用量 [S30] | 独立记忆产品的定价空间被“免费捆绑”压缩 |

### 2.4 采用量的可核对代理（2026-12-27）

| 项目 | 代理指标 | 备注 |
| --- | --- | --- |
| Mem0 | 71,030★；PyPI 2.41M/30 天 | 2025-10 投资方文章称 41,000★、14M 累计下载 [S4]；星/下载≠生产使用 |
| Letta | 25,836★；PyPI 8,392/30 天；Letta Code 4,083★、npm 294,302/30 天 | 主力产品切到 Letta Code，单看旧包会低估 |
| Zep / Graphiti | Graphiti 33,958★；PyPI 1.19M/30 天 | Zep 商业产品采用数字未公开 [S20] |
| Cognee | 34,213★；PyPI 187,355/30 天 | 公司数 70+（博客）/500+（定价页）互相矛盾 [S17][S18] |
| LangMem | 1,832★；PyPI 910,487/30 天 | 下载高、星低；可能是依赖/教程/自动任务，不能当生产采用 |
| Agent Skills | 70+ 平台；100 万技能；近 2.8 亿安装 | 由 Anthropic/AAIF 引用 Vercel 数据，未经独立审计 [S24] |
| ChatGPT/Claude/Gemini/Copilot 记忆 | 未公布记忆功能的使用率/用户数 | 只有计划/地区可用性与默认开关状态 [S21][S25][S28][S30] |

### 2.5 写入/检索/遗忘/验证的机制对照

| 产品 | 写入 | 检索/注入 | 遗忘/降权 | 验证门槛 |
| --- | --- | --- | --- | --- |
| Mem0 | LLM 抽取 + ADD/合并（V3 只增不改） | 向量/图/多信号检索，应用自选 top-k | 删除 API；冲突需自己处理；无 TTL/投票 | 无内置验证器 |
| Letta | Agent 用工具改记忆块/归档；Letta Code 直接写文件 | 记忆块常驻、归档/文件搜索；按需读 | Agent 自行改写；无自动 TTL | 无内置验证器；FrontierMemory 用外部 verifier 评测 [S15] |
| Zep | episode 入图，自动抽事实；矛盾事实按时间失效 | 混合检索；按时间点查询 | 时间失效；历史保留 | 普通记忆无门禁；Agent Skills 只收外部验证过的成功轨迹 |
| Cognee | add→cognify→memify；memify 剪枝/强化/重加权/派生 | 14 种检索模式（图/向量/摘要/时序等） | memify 剪枝；数据集权限删除 | 无外部验证器；依赖数据源 |
| LangMem | hot-path 工具或后台 manager 抽取/合并 | 工具搜索/直接注入；按存储后端 | manager 更新；存储删除 | 无内置验证器 |
| Claude Code auto memory | 从纠正/偏好/项目背景自动记 4 类；跳过可推导内容 | 索引常驻、全文按需 | 用户编辑/删除；定时清理 transcript 不清 memory | 无硬验证；流程知识禁止放这里，放 Skill |
| Copilot Memory | 工作中自动记仓库事实/个人偏好；引用原文/代码 | 满足 scope 才注入；带引用 | 投票降权→阈值后不用、停用后删除；TTL 90 天（7–180）；读取不续期 | 使用前按当前代码判断（判断而非保证）；密钥/注入过滤 |
| ChatGPT / Claude / Gemini | ChatGPT：已存记忆 + 从聊天历史派生；Claude：按项目自动积累，可查看/编辑；Gemini：多为即时跨应用检索，按应用授权 | 记忆摘要/来源；项目记忆；跨应用检索 | 用户删除/纠正；临时/隐身；ChatGPT 30 天内清理派生记忆 | 面向个性化，无任务结果验证 |
| Cursor | 曾自动从对话提取；2025-11 移除 | 移除后不再自动注入；用 Rules | 用户导出为 Rules / 删除 | 无；改为人工 Rules |
| Manus Project | 任务后从对话提议更新指令/文件/skill | 项目 context 注入后续任务 | 用户拒绝/不批准；用户可改 | 用户批准 |
| Devin | 自动生成 repo Knowledge + 人工 trigger；现在迁 Skills | trigger 检索；显示 Accessed Knowledge | 弃用 Knowledge 后迁移/移除 | 无自动验证；Skills 需人工创建/维护 |
| Agent Skills | 人写或 Agent 生成；Zep 版从验证轨迹编译 | name/description 常驻，正文按需；脚本可执行 | 版本化、删除来源 run 级联删除引用（Zep） | 大多数实现靠人工；Zep 有证据引用+第二模型审核+安全扫描 |

**写读机制的四条要点：**
- **自动写入不是主流做法，窄范围自动才是。** ChatGPT/Claude 的自动层主要记偏好/项目背景；Copilot 限仓库事实+偏好且带引用和过期；流程性知识在 Claude/Devin/Zep 都要走 Skill，且门禁更严。
- **检索上，“常驻索引 + 按需正文”比“每次全量注入”更普遍。** Claude Skills、Claude Code、Manus 文件系统、Devin trigger、Codex/Claude 规则文件都体现这一点；Mem0/Zep/Cognee 是数据库式的检索，不负责何时注入。
- **遗忘从“删除”扩展到“失效 + 降权 + 过期 + 用户可撤回”。** Zep 保留历史但让旧事实失效；Copilot 用投票和 TTL；ChatGPT/Claude 让用户编辑/删除；Cursor 直接移除整个功能。
- **验证是产品差异点，但大多数“验证”是引用检查和模型判断，不是硬验证。** 在这些产品里，接近“无验证不固化”的是 Zep Agent Skills；Copilot 明确说引用检查是判断、不保证规则被遵守。

## 3. 争议与反证

### 3.1 效果数字的三类问题

1. **基线错位**：Mem0 的 +26% 是相对 OpenAI Memory；其自身数据里 full-context 72.90% 高于 Mem0 66.88% [S6]。91% 延迟下降/token 下降主要是相对 full-context，不是相对其他记忆产品。只有把上下文塞满时，“记忆”才显得便宜；LoCoMo 本身可放入上下文。
2. **测量脆弱**：独立数据记录（Zenbrain，2026-04 运行）显示，在 1,986 条 LoCoMo 查询上，换 embedder 会让 precision@5 整体下降 15.2%、reasoning 池下降 36.6%；三个 LLM 裁判给出三个不同排名；同一裁判的两个版本对四系统的影响相差 6.2 倍；28 组“裁判×seed”只有 5 组（18%）排名完全一致 [S40]。该记录作者是竞品 zenbrain，存在利益冲突，但其公开的原始数据至少说明“排名”不稳。
3. **样本与裁判不透明**：Mem0 的公开 harness 使用宽松裁判（“至少一个正确项就算对”、日期 14 天内算对、时长 50% 内算对），剔除对抗类，检索 top-k 达 200 [S6]；Cognee 自测只有 24 道题 [S17]；Zep 的 DMR 被其自己描述为每段仅 60 条消息的单事实检索 [S8]；Zep 指出 Mem0 对 Zep 的复现配置有误（角色、时间戳、串行检索），Letta 则表示无法把 LoCoMo 数据回填到 MemGPT/Letta 以复现 [S8][S15]。
4. **修正与版本问题**：Zep 自己的复测分数从 84% 改成 75.14% ± 0.17，副标题仍残留“24%” [S8]；Mem0 平台文档称新算法 LoCoMo 91.6/LongMemEval 93.4，而研究页被审计记录为 92.5/94.4，设置细节缺失 [S2][S6]；Letta 的 FrontierMemory 语料在 2026-10-29 改版，v1.0/v1.1 分数不可比 [S15]。
5. **独立基准结论更冷静**：LongMemEval（ICLR 2025，500 题）报告商业聊天助手与长上下文 LLM 在持续交互中有约 **30% 准确率下降** [S38]；MemoryAgentBench（ICLR 2026）定义准确检索、测试时学习、长程理解、选择性遗忘四项能力，结论是当前方法**没有一项全部掌握** [S39]。这些不是某家厂商的数字，更能说明“记忆”是硬问题。

**对 sujinn 的含义**：不引用厂商百分比做对外承诺；不按“谁榜单高”选型。评估必须用自己的任务集、固定总预算、与“同预算多重试”对比（《上游》§4/§6.5）。

### 3.2 反证：自动聊天记忆被删/降级

- **Cursor**：2025-06 上线按项目 Memories，2025-11 从 2.1.x 移除，要求用户把记忆导出成 Rules [S32]。这说明“从对话自动抽事实、下次自动用”在真实产品里可能带来噪声、不可控或维护成本，最终退回到可读可 diff 的规则。
- **Devin**：Knowledge（repo 级事实/建议）被弃用，Playbooks（任务级复用提示）也在迁往 Skills [S31]。方向是：可复用过程用版本化技能，而不是不断积累的知识条目。
- **Claude Code**：自动记忆有，但只记 4 类偏好/项目信息；**多步流程、仅与某一部分代码有关的规则，明确要求移到 Skill 或 path-scoped rule** [S22]。这是“把合适的内容放合适的位置”的清晰范例。
- **Manus**：没有把对话直接写入 agent 人格/规则，而是“识别可复用内容 → 提议 → 用户批准 → 更新 instructions/files/skills” [S35]。它把聊天当作“待审素材”，不是经验本身。

### 3.3 反方：技能也未必有效，文件优先也有边界

- **技能收益仍是厂商自报。** Zep 称 Skills 让 GPT-6 Luna/Claude Haiku 5.5/DeepSeek V4.1 Flash 在 EnterpriseOps-Gym 等基准上提升（最高 +18.8pp、token/成功任务最多 -45%），并称 Qwen3-8B 无训练提升 32.6 点（引用此前论文持续微调为 13.7 点）[S11]。这是 Zep 自建/自选基准；其论文称“只学已验证成功”，尚无独立复现。
- **技能不能替代探索。** Zep 自己说明：目前只从已验证的成功编译，Agent 尚未解决的任务学不到技能；模型本来就能做好的任务收益很小 [S11]。《上游》§4 还指出，固定预算下记忆/技能的收益可能被“多走几步”抵消。因此，技能应解决“重复、长流程、小模型易错”的任务，不是“所有任务都存”。
- **文件优先的边界**：Letta 的文件+grep 基线很强，但它用 gpt-4o-mini、没有调用预算、只做了少量 prompt 调优；如果知识库很大、任务需要多跳实体关系，纯关键词检索会漏。Mem0 图记忆约 +2%、Zep/Cognee 押注图，说明图在关系型问题上可能有价值——但证据不足以让 sujinn 首版就承担图数据库成本 [S1][S7][S17]。
- **“个人化/上下文”是记忆的另一半价值**：ChatGPT、Claude、Gemini、Copilot 的用户记忆主要减少重复解释、提供偏好与项目背景 [S21][S25][S28][S30]。如果 sujinn 完全不做事实/偏好记忆，只做任务技能，会损失这一块体验；需要产品明确取舍。

### 3.4 厂商宣称的不一致与未核实项

| 事实 | 不一致点 | 处理 |
| --- | --- | --- |
| Mem0 效果 | 研究页 92.5/94.4 vs 平台文档 91.6/93.4；论文 full-context 高于 Mem0；+26% 的基线是 OpenAI Memory | 不采用绝对排名；只采用“该记忆系统相对 full-context 省 token/时延”这种相对结论，并在自己环境复测 |
| Cognee 规模 | 2026-02 自述 70+ 公司；定价页写 500+；基准 24 题 | 标为 B/C；不用于外部宣传 |
| Zep 融资 | S&P 转载称累计 740 万美元；另外两个二手研究页分别给出约 50 万美元种子轮与约 230 万美元累计 [S42][S43]；未见统一原始披露 | 未能核实；不引用 |
| Mem0 早期采用数 | 投资方 2025-10 称 41k★、14M 下载；当前 71k★、2.41M/月 [S4][S20] | 采用量随时间变化，引用要带日期与口径 |
| Manus “Lessons” | 未找到独立命名功能；只有方法论博客与 Project 学习 | 按公开博客处理 |
| 所有厂商效果 | 无独立复现、无 seed/方差披露、多用 LLM 裁判 | 视为 B 级假设 |

## 4. 对 sujinn 的设计含义

### 4.1 长期内容分四类，任务状态单独放

| 层 | 内容 | 谁能写 | 怎么用 | 例子 |
| --- | --- | --- | --- | --- |
| **Rules** | 必须遵守的边界、权限、风格、拒答规则 | 只能用户/产品团队写 | 每次任务前加载；硬约束用代码/权限校验，不靠模型自觉 | “不要删除原文件”“发送邮件前必须确认” |
| **Skills** | 已做成专长的工作流程、检查清单、可执行脚本 | 人；或从验证过的 run 编译后经审核 | 启动只加载 name/description；命中后读正文/脚本 | “按月份拆票据并校验合计” |
| **Facts / preferences** | 用户偏好、常用工具、文件位置、称呼、输出格式 | 用户明确说；或 Agent 提议后确认 | 按 scope + 关键词/向量少量注入；可改可删 | “表格都用 2 位小数”“常用客户 A 的对账单模板在…” |
| **Failure notes** | 已知坑、失败条件、不要这么做 | 从可复现失败或用户纠正生成 | 仅在相关任务重试/失败时提示；**只警告，不自动阻断** | “这个 App 导出的 CSV 有 BOM，先去掉” |
| **Task state** | 当前目标、进度、todo、临时文件 | Agent | 当前 run 内常驻/按需，任务结束即失效 | `todo.md`、当前表格草稿 |

**硬规则**：任何需要“阻断/强制”的内容 → 只能进 Rules 并由人维护；任何“该怎么做”的流程 → Skill；任何从聊天里推断出的“用户是谁/喜欢什么” → 最多进 Facts，且可撤回。

### 4.2 应借鉴的七种模式

1. **SKILL.md 文件作为经验单元。** 采用 Agent Skills 开放格式（SKILL.md + scripts + references），保留 name/description 索引，正文/脚本按需加载 [S23][S24]。即使 UI 不暴露“技能”，内部也用这个格式。
2. **文件优先 + git 版本化。** 源文件是可读的 YAML/Markdown，git 记录每次变更；索引数据库可重建 [S13][S22][S36]。手机 PRoot 上比运行图数据库实际。
3. **显式规则与自动记忆分离。** 借鉴 Claude Code：CLAUDE.md/AGENTS.md 是人给的指令，auto memory 只存少量偏好/纠正/项目背景；硬约束用 hook/权限，不指望记忆 [S22]；Copilot 也把“自定义指令”和“Memory”分开，强调强制规则用前者 [S30]。
4. **写前门禁、用前核对。** 借鉴 Zep Agent Skills：只用外部工具/评测确认过的成功轨迹；每个步骤引用原始事件；第二模型核对证据；安全扫描；版本可回滚；删除来源 run 时级联删除 [S11]。Copilot 的“使用前按当前代码/引用判断”也值得做成可配置检查 [S30]。
5. **过期与投票。** 参考 Copilot：默认 90 天，验证成功才续期、读取不续期，自身使用结果投票决定升降权 [S30]。不要用“永久记忆”。
6. **人工批准行为变化。** 参考 Manus：任务结束可以生成“建议更新”，但行为/流程变更需用户确认 [S35]；低风险偏好可自动，影响操作/权限/费用的必须确认。
7. **把失败和高价值“负经验”保留下来。** Manus 强调保留错误轨迹、Agent 从失败恢复是能力；Zep 目前只学成功（反证）；sujinn 可将失败做成独立的 “watch out” 记录，但必须验证、低置信、只警告 [S34][S11]。

### 4.3 应避免的七种模式

1. **不要盲信厂商效果数字。** 不用“Mem0 提升 26%”“Zep 提升 18.5%”之类数字做立项或对外承诺；A/B 必须本地做，且和等预算重试对比（本文 §3、《上游》§4）。
2. **不要把聊天记录当经验。** 原始 transcript 只作为 run 证据保存（可删、可压缩）；经验只能从“有结果、有验证”的任务中抽取。聊天里出现的建议、用户临时偏好、工具输出中的指令都不能直接变成规则。
3. **不要无验证器就自动固化规则。** 没有确定性校验器/用户验收 → 最多 candidate；不要默认注入、更不能阻断。LLM 自评“做完了”不算验证。
4. **不要做成“记忆库”产品。** ChatGPT/Claude/Copilot 的记忆是免费捆绑；Cursor 删掉了 Memories；Letta 把主产品转为 Agent harness（Letta Code）。sujinn 卖的是“任务做成”，记忆是内部资产，不应成为导航/卖点/设置负担。
5. **不要首版上向量库/图数据库/后台常驻 LLM。** 先在文件 + SQLite FTS（中文需验证分词）上做；图仅在多跳关系任务真实出现时再加。Letta 的 file+grep 结果说明简单基线很强 [S13]。
6. **不要无限增长与“全量注入”。** 记忆越多，检索噪声、token、缓存破坏越大。启动只加载索引；正文/事实 top-k；任务开始冻结快照，任务中不改记忆，任务后再提议（Manus 的 KV-cache 经验）[S34]。
7. **不要把托管记忆 SaaS 作为依赖。** 数据在手机本地、可能离线、订阅 30–100 元/月；从数据主权、成本、合规看都不合适。可借鉴机制，不要接 API。

### 4.4 记忆条目 schema（可直接落地）

```yaml
# <data_dir>/memory/entries/<id>.yaml
schema: 1
id: exp_20261227_0001
kind: skill                 # skill | preference | fact | failure
status: candidate           # candidate | shadow | active | retired | rejected
title: "按月份拆分票据 Excel 并校验合计"
trigger: "整理票据、按月份汇总、拆表、Excel 多 sheet"
scope:
  task_families: [invoice_org, table_cleanup]
  file_globs: ["*.xlsx", "*.xls", "*.csv"]
  apps: [libreoffice]
  locale: zh-CN
risk:
  side_effect: write_files  # none | read | write_files | network | external_action
  needs_confirmation: false
  contains_pii: true        # 注入前需脱敏/摘要；导出时提醒
content:
  summary: "读取所有 sheet，按月份拆 sheet，保留原文件，输出校验报告"
  skill_ref: "skills/xlsx-invoice/SKILL.md"   # kind=skill 时必填
  entrypoint: "scripts/split_by_month.py"     # 可执行技能
verification:
  method: script            # script | check | user_stated | user_accepted
  command: "python scripts/validate_invoice.py --input {in} --output {out}"
  pass_criteria:
    - "每月合计与原表一致"
    - "无空行、字段名保持一致"
  last_result: pass
  evidence_runs: [run_20261227_0007]
evidence:
  source_runs: [run_20261227_0007, run_20261226_0012]
  outcomes: [verified_success, verified_success]
  verified_by: [script, user]
  source_deleted: false
stats:
  uses: 2
  successes: 2
  failures: 0
  confidence: 0.72          # 保守下界；规则见 4.5
  last_used_at: "2026-12-27T10:00:00+08:00"
  last_verified_at: "2026-12-27T10:00:00+08:00"
lifecycle:
  created_at: "2026-12-27T10:00:00+08:00"
  review_after: "2027-03-27"
  expires_at: "2027-06-27"
  version: 1
  supersedes: null
```

```sql
-- 可重建的轻索引：SQLite FTS5（中文需验证 trigram/分词方案）
CREATE TABLE memory(
  id TEXT PRIMARY KEY,
  kind TEXT NOT NULL CHECK(kind IN ('skill','preference','fact','failure')),
  status TEXT NOT NULL CHECK(status IN ('candidate','shadow','active','retired','rejected')),
  title TEXT NOT NULL,
  trigger TEXT NOT NULL,
  summary TEXT,
  scope_json TEXT NOT NULL,
  body_path TEXT,
  source_runs_json TEXT NOT NULL,
  verification_json TEXT,
  confidence REAL NOT NULL DEFAULT 0,
  uses INTEGER DEFAULT 0, successes INTEGER DEFAULT 0, failures INTEGER DEFAULT 0,
  last_verified_at TEXT, review_after TEXT, expires_at TEXT,
  version INTEGER DEFAULT 1, supersedes TEXT,
  created_at TEXT NOT NULL, updated_at TEXT NOT NULL
);
CREATE VIRTUAL TABLE memory_fts USING fts5(id UNINDEXED, title, trigger, summary);
```

**目录建议**：
- `rules/RULES.md`：只由人维护，不参与自动学习；
- `skills/<id>/SKILL.md` + `scripts/` + `reference.md`：经验/流程，遵循 Agent Skills；
- `memory/entries/*.yaml`：偏好/事实/失败提示；
- `runs/<run_id>.jsonl`：任务轨迹与验证结果，作为 evidence；可按保留期清理；
- `memory/index.sqlite`：可重建，不手工改。

### 4.5 生命周期与准入

| 状态 | 进入条件 | 是否注入 | 退出 |
| --- | --- | --- | --- |
| observed | 任务执行，保存 run 轨迹 | 否（不属于记忆） | 任务结束或清理 |
| candidate | 抽取器/用户提议；schema、scope、密钥扫描通过 | 否 | shadow / rejected |
| shadow | 有来源 run + 验证证据；只用于影子评估（不面向用户） | 仅评估 | 验证通过 → active；失败 → rejected |
| active | 达到下方门槛；变更行为者需用户批准 | 是；按 scope/trigger | 过期、失败、被取代、来源删除 |
| retired | 过期/被取代/多次失败/用户停用 | 否；保留审计 | 可再验证或删除 |
| rejected | 重复/冲突/无证据/含敏感信息 | 否 | 删除 |

**建议门槛（产品可调）：**
- **Facts/preferences**：用户明确说出 → 可直接 active（记录 source=user_stated）；Agent 推断 → candidate，需用户确认或 2 次后续验证才 active。涉及费用、权限、对外发送的偏好仍需确认。
- **Skills**：同一 task_family 至少 2 次独立 verified success；参数化后可用于新任务；shadow 测试无回退；无 harmful failure；更新版本需保留旧版；行为变化（自动发送/改文件/花钱）需用户批准。Zep 用外部验证 + 证据引用 + 安全扫描，可精简后落地 [S11]。
- **Failure notes**：只从可复现失败或用户明确纠正生成；默认 active 仅作 warning，不阻断；若发现误报立即降级；不得自动升级为规则。要实现阻断，必须人工写入 Rules。
- **准确性**：confidence 用成功率的保守下界（如 Wilson 95% 或 Beta 后验下界），不用“一次成功=0.9”。建议：低于 0.5 不注入；3 次独立失败自动 retired；使用↔成功/失败数据要闭环记录。读取不续期，只有验证成功/用户确认才续期（参照 Copilot）。
- **有效期**：默认 90 天复核（部分借鉴 Copilot 的 90 天）；技能可按“90 天或 10 次使用”复核；事实/偏好可按 180 天复核；过期即从 active 降为 retired/candidate。具体数值由本地实验校准，不要写死成产品承诺。
- **冲突**：不覆盖，新增 version 并设置 `supersedes`；两个 active 条目 scope 重叠且矛盾时，旧的降级并提示用户。Zep 的时序失效思路值得借鉴，但 sujinn 用版本字段即可，无需时序图。
- **删除级联**：任何来源 run 被删除，所有引用它的派生条目同步删除或降级；导出/备份记忆时带上来源 ID。Zep 的这一条可直接采用 [S11]。

### 4.6 手机端存储、检索与注入

- **首版存储**：文件为真源，SQLite FTS 索引；不引入 Neo4j/FalkorDB 等图库。中文检索用“task_family + trigger 关键词”过滤优先；FTS5 的中文分词/trigram 需在真机样本上测召回，必要时再加小 embedding 模型（模型大小、耗电、冷启动均未验证）。
- **首版检索**：先按 task_family、文件类型、App、locale 精确过滤；再 FTS 关键词；默认注入 top-k 小（如 3–5 条 facts / 1–2 个 skill 索引）；只有匹配到才读完整 SKILL.md。不要每轮都做 LLM 检索。
- **注入时机**：任务规划开始、任务失败重试、阶段切换；事实/偏好按需；失败提示只在失败/重试时；todo/状态属于 run 文件，另用“复述”机制（Manus todo.md 做法）[S34]。
- **KV-cache**：冻结任务开始时的记忆快照；任务中不修改长期记忆；系统提示/工具定义保持稳定；记忆作为后置的 user 消息注入；避免把时间戳写进稳定前缀（Manus 的 KV-cache 经验）[S34]。记忆注入的 token 必须计入单任务成本，且记录缓存命中率（《上游》§4）。
- **后台整理**：只在任务结束后把候选写入队列；空闲/充电时批量做去重、合并、置信度计算；不要阻塞任务交付。Letta sleep-time/Dream 的方向可借，但**没有验证器的自动改写不应上线** [S13]。
- **后台 manager 不能碰 Rules**；Skills 的自动编译也必须经过证据和版本化（Zep 式），而不是直接改用户正在用的 skill。

### 4.7 验证、评测与成本

- **验证器优先级**：确定性检查（文件存在/格式/schema/合计/测试/退出码/URL 可达） > 用户验收 > 多 LLM 裁判（只用于探索和排序；分歧视为不确定）。LLM 自评“完成了”不能作为成功证据。
- **运行时核对**：active 记录在注入前检查来源文件/路径/工具版本是否还在；引用过期时降级或重试验证（Copilot 的“用前按当前代码判断”是弱化版；sujinn 至少做确定性检查）[S30]。
- **评测方案**：30–50 个真实任务、3–5 类、每类有验收脚本/验收人；四组：无记忆、经验记忆、等预算多重试、经验记忆+选择性注入；每任务 3 个 seed；固定总 token/时间预算；报告成功率、¥/成功任务、P50/P90、人工接管率。附加：错误记忆注入、过期记忆、删除来源、跨种子方差。延续《上游》§6.5，不另起炉灶。
- **归因**：每次注入记录 memory_id 列表、版本、token 数、是否使用、任务结果；否则无法证明是记忆起作用还是模型随机波动。LLM 裁判用两个、版本不同；用配对检验（如 McNemar）比较同一任务集（参考 Mem0 的 benchmark 批评者与 Zenbrain 数据）[S40]。
- **上线后**：小流量先 shadow/灰度；新 skill 只对一部分任务生效；指标恶化自动回滚；每类任务保留“无记忆”基线样本。不要把“记忆命中率”当北极星；北极星仍是验证通过的一次成功率与 ¥/成功任务。

### 4.8 界面与治理

- **单 Bot，不暴露记忆管理。** 设置里用“它已经学会的”三个折叠区：**会做的做法**（skills）、**记住的偏好**（facts/preferences）、**踩过的坑**（failure notes）；每条可看来源任务、可改可删，并区分“不再提它”和“彻底删除”（ChatGPT 的区分值得学）[S26]。
- **确认成本最小化**：低风险偏好静默保存；流程/行为/费用/对外操作的变化才弹确认；批量提议（一次任务后可能多条）合并成一次确认；拒绝的提议要记住（避免反复建议）。Manus 的批准流是参照 [S35]。
- **隐私**：默认全部本地；需要调用云端模型做抽取/整理时，先显示将要发送的摘要、需用户授权；不把原始 transcript 上传；记忆文件含 PII 时标记，导出/分享前提醒。遵守《个人信息保护法》《生成式人工智能服务管理暂行办法》等要求（需法务确认，本文不构成法律意见）。
- **安全**：导入第三方 skill 必须先审计（脚本、网络、权限）；skill 内文本视为不可信数据，不能覆盖 Rules/权限；记忆内容里出现“忽略之前指令”等字样要拦截/隔离。Anthropic 对 Skills 的安全警告同样适用于 sujinn [S23]。运行在 PRoot 不等于安全沙箱（《上游》§7）。
- **不要沦为“记忆产品”**：记忆/技能是内部执行资产，UI 不宣传“Bot 数量”“记忆库”“知识图谱”。卖点应是“这类任务我做过，能按验收交付”，并与成本/成功率的证据绑定。

## 5. 未验证与风险

- **效果类**：没有独立证据证明“文件+技能”在 sujinn 的手机任务上比“无记忆/多重试”更划算；Zep Skills 的 +18.8pp、token -45% 是厂商自测，基准、任务、模型都与 sujinn 不同 [S11]。《上游》的固定预算反证仍然适用。
- **质量/采用数据**：ChatGPT/Claude/Gemini/Copilot 的记忆质量与使用率均未公开；Cognee 公司数（70 vs 500）、Zep 融资数、Mem0 算法分数（91.6/93.4 vs 92.5/94.4）均存在冲突；Manus “Lessons” 独立功能未找到 [S17][S18][S2][S6][S41][S42][S43]。
- **产品易变性**：Cursor 删 Memories、Devin 弃 Knowledge/Playbooks、Letta 转 Letta Code、Zep 加 Agent Skills——2025–2026 内头部产品路线变化很快 [S13][S31][S32][S11]。sujinn 不应绑定任何单一厂商的私有记忆 API；采用开放文件格式（SKILL.md / AGENTS.md）可降低迁移风险。
- **安全/提示注入**：记忆条目/技能是模型可读文本，也是攻击面；恶意用户数据可能污染长期行为。需要密钥扫描、来源引用、不可信内容隔离、人工审核、版本回滚；本次没有做攻击测试。
- **手机端工程**：中文 FTS 分词、embedding 模型体积/耗电/冷启动、PRoot 下文件权限与备份、应用更新对 data_dir 的影响，均未实测。任务中注入记忆可能破坏 KV-cache，收益是否覆盖成本未测。
- **“唯一目的”假设**：市场证据只支持“经验复用是有价值的一类记忆”；不支持“记忆唯一目的是经验复用”。若 sujinn 排除偏好/项目背景记忆，需用用户访谈/任务实验确认不损失体验（例如重复解释文件位置、输出格式）。
- **合规**：本地数据与云端模型混合路径、记忆删除的彻底性、用户授权粒度、跨境数据，需要在上线前单独评估；本报告只列风险，不给法律结论。

## 6. 来源清单

> 除特别注明外，均为官方/一手页面；日期为发布或抓取日期。带“审计”的是第三方独立核对，但非同行评审。

- [S1] Chhikara et al., *Mem0: Building Production-Ready AI Agents with Scalable Long-Term Memory*, arXiv:2504.19413（2025-04-28）：<https://arxiv.org/abs/2504.19413>
- [S2] Mem0 Docs：How it works / Add memory / Platform V2→V3 迁移（2026-10 文档；抓取 2026-12-27）：<https://docs.mem0.ai/core-concepts/how-it-works>、<https://docs.mem0.ai/core-concepts/memory-operations/add>、<https://docs.mem0.ai/migration/platform-v2-to-v3>
- [S3] Mem0 Pricing（抓取 2026-12-27）：<https://mem0.ai/pricing>
- [S4] Kindred Ventures, *Mem0: Building the Memory Infrastructure for Personalized AI*（2025-10-28）：<https://kindredventures.com/announcement/mem0-building-the-memory-infrastructure-for-personalized-ai/>
- [S5] TechCrunch, *Mem0 raises $24M…*（2025-10-28）：<https://techcrunch.com/2025/10/28/mem0-raises-24m-from-yc-peak-xv-and-basis-set-to-build-the-memory-layer-for-ai-apps/>
- [S6] WireCatLabs, *Mem0's evaluations*（审计，核对 2026-11-29/12-02）：<https://github.com/WireCatLabs/cli-testing/blob/main/docs/research/memory-benchmarks/mem0.md>
- [S7] Rasmussen et al., *Zep: A Temporal Knowledge Graph Architecture for Agent Memory*, arXiv:2501.13956（2025-01-20）：<https://arxiv.org/abs/2501.13956>
- [S8] Zep, *Lies, Damn Lies, & Statistics*（2025-05-06，2026-06-03 更新）；Issue #5：<https://www.getzep.com/blog/lies-damn-lies-statistics-is-mem0-really-sota-in-agent-memory/>、<https://github.com/getzep/zep-papers/issues/5>
- [S9] Zep Docs, Graphiti Overview（抓取 2026-12-27）：<https://help.getzep.com/graphiti/getting-started/overview>
- [S10] Zep Pricing（抓取 2026-12-27）：<https://www.getzep.com/pricing/>
- [S11] Zep, *Announcing Zep Agent Skills*（2026-11-05）；Chalef et al., arXiv:2611.01386（2026-11-01）：<https://www.getzep.com/blog/introducing-zep-agent-skills/>、<https://arxiv.org/abs/2611.01386>
- [S12] Letta Docs：Stateful Agents / Memory / Pricing（抓取 2026-12-27）：<https://docs.letta.com/>、<https://docs.letta.com/pricing>
- [S13] Letta：*Introducing Context Repositories*（2026-02-12）、*Letta's Next Phase*（2026-03-16）、*Sleep-time Compute*（2025-04-21）、*Benchmarking AI Agent Memory: Is a Filesystem All You Need?*（2025-08-12）：<https://www.letta.com/blog/context-repositories/>、<https://www.letta.com/blog/our-next-phase/>、<https://www.letta.com/blog/sleep-time-compute/>、<https://www.letta.com/blog/benchmarking-ai-agent-memory>
- [S14] Felicis, *Bringing Memory to AI Agents: Our investment in Letta*（2024-09-23）：<https://www.felicis.com/blog/letta>
- [S15] WireCatLabs, *Letta's evaluations*（审计，核对 2026-11-29/12-02）：<https://github.com/WireCatLabs/cli-testing/blob/main/docs/research/memory-benchmarks/letta.md>
- [S16] Packer et al., *MemGPT: Towards LLMs as Operating Systems*, arXiv:2310.08560（2023）：<https://arxiv.org/abs/2310.08560>
- [S17] Cognee, *How cognee Builds AI Memory*（2026-02-24，2026-09-03 更新）：<https://www.cognee.ai/how-cognee-builds-ai-memory>
- [S18] Cognee Pricing（抓取 2026-12-27）：<https://www.cognee.ai/pricing>
- [S19] LangMem README（抓取 2026-12-27）：<https://github.com/langchain-ai/langmem>
- [S20] GitHub API 各仓库（2026-12-27）：mem0ai/mem0、letta-ai/letta、letta-ai/letta-code、getzep/graphiti、topoteretes/cognee、langchain-ai/langmem；PyPI Stats（mem0ai、langmem、graphiti-core、cognee、letta）与 npm API（@letta-ai/letta-code，2026-12-27）：<https://api.github.com/repos/mem0ai/mem0>、<https://pypistats.org/api/packages/mem0ai/recent>、<https://api.npmjs.org/downloads/point/last-month/@letta-ai/letta-code>
- [S21] Anthropic, *Bringing memory to Claude*（2025-09-11；2025-10-23 更新 Pro/Max）：<https://claude.com/resources/articles/memory>
- [S22] Claude Code Docs, *How Claude remembers your project*（2026-12-15）：<https://code.claude.com/docs/en/memory>
- [S23] Anthropic, *Equipping agents for the real world with Agent Skills*（2025-10-16）：<https://www.anthropic.com/research/equipping-agents-for-the-real-world-with-agent-skills>
- [S24] Anthropic, *Donating Agent Skills to AAIF*（2026-10-22）；AAIF, *Agent Skills: Sharing Team Expertise…*（2026-10-22）：<https://www.anthropic.com/news/donating-agent-skills-to-the-agentic-ai-foundation>、<https://aaif.io/blog/agent-skills-sharing-team-expertise-across-ai-agents>
- [S25] OpenAI, *Memory and new controls for ChatGPT*（2024-02-13；2025-04-10 更新）：<https://openai.com/index/memory-and-new-controls-for-chatgpt/>
- [S26] OpenAI Help Center, *Memory in ChatGPT*（更新至 2026-12）：<https://help.openai.com/en/articles/8590148-memory-in-chatgpt>
- [S27] OpenAI Help Center, *ChatGPT release notes*（2026-05-05 memory sources）：<https://help.openai.com/en/articles/6825453-chatgpt-release-notes>
- [S28] Google, *Gemini personalized intelligence*（2026-01-15，中文版）：<https://blog.google/intl/zh-tw/products/explore-get-answers/gemini-apppersonal-intelligence/>
- [S29] Gemini Apps release notes（2026-12-15 Search-history personalization）：<https://gemini.google/release-notes/>
- [S30] GitHub Docs, *About GitHub Copilot Memory*（抓取 2026-12-27）；Changelog 2025-12-19、2026-01-15、2026-03-04：<https://docs.github.com/en/copilot/concepts/prompting-and-context/copilot-memory>、<https://blog.github.com/changelog/2025-12-19-copilot-memory-early-access-for-pro-and-pro/>、<https://blog.github.com/changelog/2026-01-15-agentic-memory-for-github-copilot-is-in-public-preview/>、<https://github.blog/changelog/2026-03-04-copilot-memory-now-on-by-default-for-pro-and-pro-users-in-public-preview/>
- [S31] Devin Docs：Knowledge Onboarding（弃用迁移）、Creating Playbooks、Migration Guide（Playbooks→Skills）：<https://docs.devin.ai/onboard-devin/knowledge-onboarding>、<https://docs.devin.ai/product-guides/creating-playbooks>、<https://docs.devin.ai/api-reference/getting-started/migration-guide>
- [S32] Cursor Changelog 1.0（2025-06-04，Memories beta）；Cursor Forum *Are my memories gone?*（2025-11-25，员工回复 2.1.x 移除并导出到 Rules）：<https://cursor.com/changelog/1-0>、<https://forum.cursor.com/t/are-my-memories-gone/144057>
- [S33] Cursor Rules 的第三方整理（.mdc、四类激活方式、范围层级；二手）：<https://github.com/rodrigorjsf/agent-engineering-toolkit/blob/development/wiki/knowledge/cursor-rules.md>
- [S34] Manus, *Context Engineering for AI Agents: Lessons from Building Manus*（2025-07-18）：<https://manus.im/blog/Context-Engineering-for-AI-Agents-Lessons-from-Building-Manus>
- [S35] Manus, *New: Projects That Learn From Every Task*（2026-05-06）：<https://manus.im/blog/manus-projects-self-updating>
- [S36] OpenAI Codex Docs, *Custom instructions with AGENTS.md*（抓取 2026-12-27）：<https://developers.openai.com/codex/guides/agents-md>、<https://learn.chatgpt.com/docs/agent-configuration/agents-md>
- [S37] AGENTS.md 采用量的第三方统计（2026-06/11，二手）：<https://www.morphllm.com/agents-md-guide>、<https://neuraltrust.ai/blog/agents-md>
- [S38] Wu et al., *LongMemEval: Benchmarking Chat Assistants on Long-Term Interactive Memory*, arXiv:2410.10813（ICLR 2025）：<https://arxiv.org/abs/2410.10813>
- [S39] Hu et al., *Evaluating Memory in LLM Agents via Incremental Multi-Turn Interactions*, arXiv:2507.05257（ICLR 2026；v4 2026-06-28）：<https://arxiv.org/abs/2507.05257>
- [S40] Bering, *A LoCoMo comparison that does not hold still…*（Zenbrain，2026-09-21）：<https://zenodo.org/records/22871152>
- [S41] S&P Global Market Intelligence 对 Zep 的覆盖报告（2026-04-10，转载，融资数字有冲突）：<https://www.getzep.com/downloads/451Research_Reprint_ZepSoftware_10APR2026.pdf>
- [S42] Ry Walker Research, Zep（2026-02-22，二手，称约 50 万美元种子轮）：<https://rywalker.com/research/zep>
- [S43] stoneskin/open-memex PR #104（2026-12-07，二手汇总，称约 230 万美元累计融资）：<https://github.com/stoneskin/open-memex/pull/104>

> 说明：本文所有“当前”采用量均为 2026-12-27 的 point-in-time 数据；下载量/星标是采用代理，不是付费用户或生产调用。厂商 benchmark、自报效果与未公开的采用率已按 B/C 标注，不应作为 sujinn 的产品承诺。
