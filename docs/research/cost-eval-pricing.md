# 任务成本/单位经济的行业度量与定价实践（2025–2026）

> 日期：2026-12-28（Asia/Shanghai）。只读调研，仅新增本文件，未改代码、未 git commit。
> 前置：`deep-00-synthesis.md`、`deep-05-cost-unit-economics.md`、`deep-08-trust-compliance.md`。本文不重复 token 价目推导与合规清单。
> 范围：全球 2025–2026 的按结果/按任务/按会话/按席位/按积分定价与公开价目；FinOps 的 AI 成本管理、showback/chargeback、单位经济；毛利/退款/渠道/留存；中国 C 端与办公、小 B、工作手机。
> 证据标记：**强**=官方价目/官方帮助页/SEC 文件/官方调研，数字可逐项核对；**中**=公司自述、可信媒体、样本明确的调查；**弱**=二手转引、未审计、示例或推断。公司自述与第三方估算均在行内注明。
> 方法：完成 60+ 组检索、30+ 次全文抓取；优先官方定价页、帮助中心、上市公司/SEC、FinOps Foundation/Linux Foundation、Apple/微信官方文档。FinOps Foundation 与 Zendesk 部分页面在本环境返回 403/Cloudflare，相关数字取自其官方页面的搜索摘要或 Linux Foundation 新闻稿，已注明。所有美元按原币展示，未做汇率换算；价格均为访问时点价。

## 0. 结论速览

1. **“按成功结果”已从口号变成可执行的合同条款，但只适用于边界窄、可判定、可归因的工作。** Fin 官方规定：聊天/邮件每个 outcome $0.99，Fin Voice $1.99；一个对话最多计一次；首个回答后 48 小时内不再求助算“解决”；客户明确转人工、默认/工作区规则升级、流程失败、只打招呼不回答问题均不计费。Sierra 不公布单价，按事先约定的 outcome（工单解决、贷款发放、保险理赔等）议价；Sierra 说升级到人工“通常不收费”。**证据：强（官方）；Sierra 价格：中（仅公司原则，无价目）。** [1][2][7]
2. **单位经济的关键不是“每结果多少钱”，而是“每次尝试多少钱 ÷ 解决率”。** 一个常用示例：每次对话成本 $0.07、解决率 50%，每个计费结果的成本是 $0.14；解决率 30% 则是 $0.23。失败/重试的成本由供应商承担。Fin 财务负责人称产品上线初期毛利为负，当时解决率三成多；解决率升到六成多才改善。**证据：中（示例为第三方计算；Fin 为受访自述，非审计）。** [21][27][30]
3. **失败、重试、人工、退款是四种不同成本，不能混在一个“成功率”里。** 按结果计费时，失败尝试是供应商成本；同一对话内多次执行只计一次（Fin）；按动作计费（Salesforce）则动作消耗即计费，任务失败仍可能收费。默认转人工通常不计结果，但在既定流程内的转人工可计费。支付宝 AI 付把任务拆成授权/执行/交付状态：平台故障/未交付应退款或补偿；部分成功按可验收步骤结算；重试按 `attempt_id` 计量并用幂等键防重复扣费。**证据：强（官方规则）；中（平台建议）。** [1][2][3][14]
4. **退款必须计提，不能默认为零。** RevenueCat 2026：AI 应用退款率中位 4.2%（非 AI 3.5%），AI 最高可达 16%，生产力类约 4.1%。App Store 的标准抽成（中国大陆）2026-03-15 起为 25%，符合条件的小型开发者/小程序/首年后自动续订为 12%；微信支付标准费率 0.6%。因此 C 端毛利要同时扣渠道费、退款、支付费。**证据：中/强（平台官方；退款为订阅应用基准，非 AI 任务型产品专属）。** [25][26]
5. **FinOps 可直接借用的不是某个“AI 成本模板”，而是四层能力：成本分配 → showback/chargeback → 单位经济 → 预算/预测；AI 只改变了计量对象（token/模型/工具/人工）与波动性。** 2026 年 98% 的 FinOps 团队管理 AI 支出（两年前 31%），AI FinOps 是首要前瞻优先项；单位经济成熟实践正在增加。**证据：强（1,192 份样本，覆盖 $83B+ 云支出）。** [15]
6. **FinOps 的 Total Cost of AI（TCA）工作组给了可用的两步法，但它是工作组文稿，不是正式强制标准。** 第一步为每种采购路径算 fully loaded rate（全部成本池 ÷ 交付单位）；按“费率 × 用量”分给产品。第二步按三个驱动（产品运行时、构建与维护、团队 agent/助手）汇总，加产品专属成本（邻近软件、训练、审计、数据管道、人工复核、交付人工），最终算 cost per outcome 与 return on AI。**证据：中（官方工作组页，本环境 403，按官方搜索摘要）。** [16]
7. **Token 是计算单位，不是价值单位。** FinOps 的 Token Economics 文章强调 token 需要被计量、归因并连接到业务结果；FOCUS 用来做跨供应商归一化。Tokenomics Foundation 的 VEST 0.3（2026-12-10，草案）用 `CostAndUsage → Telemetry → Task → Outcome → Value` 五类数据建“成本—价值”桥；它把席位许可计入成本，但人工在默认口径之外，需在主口径里单列。**证据：中（行业组织草案）。** [16][18]
8. **AI 的毛利结构比 SaaS 薄。** Growth Unhinged 2026（230 家公司）：AI 功能目标毛利中位数约 50%，SaaS 为 70–80%；只有 12% 还以 >80% 为目标。Bessemer 2026 给 AI 产品 50–60% 毛利、SaaS 80–90%。Anthropic 2026 Q3 的“算力毛利”为 42%（Q2 52%），收入 79% 来自按量消费；OpenAI 2025 年毛利被媒体报道约 33%（未审计），2024 年约 40%。**证据：中（调查/公司披露）；Anthropic 强（S-1/A，经 IPO 机构转述）；OpenAI 弱（私密文件转引）。** [19][20][22][23]
9. **估值/融资数字不能替代单位经济证明。** Fin 以约 $3.6B 被 Salesforce 收购，交易时公司 ARR 约 $400M（约 9×）；Sierra 2026-11 以 $30B 估值融资 $1.75B，ARR 超 $400M（约 75×）；Salesforce Agentforce ARR 2026 Q2 超 $1.5B，但口径从该季度起纳入 Slackbot/Headless 360，且 AWU（3.2B，环比 +97%）是产出量、不是计费单位。**证据：强（公司/SEC/新闻稿）；倍数为第三方或按披露计算。** [4][7][21]
10. **消费者 AI 的留存与付费仍是硬约束。** 哈佛商学院用 1,140 亿笔交易、1.74 亿消费者：2026-04 仅 2.9% 美国消费者为至少一个主流生成式 AI 服务付费；12 个月留存 20–45%（OpenAI 约 45%，Anthropic 约 30%），Netflix/Spotify 约 70%。中国：腾讯 T-ask 2026 显示 AI 用户当前订阅付费率 9.8%，付费者 44.7% 月付 30–100 元。**证据：中/强（大样本但口径不同，不能混用）。** [24][28]
11. **中国 C 端是“订阅 + 额度倍数”，不是“无限量 30–100 元”。** Kimi 月付 ¥49/99/199/699/1399（年付折月 ¥39/79/159/559/1119）；豆包专业版 ¥68/200/500（年付 688/2048/5088）；千问办公助理 ¥19/49/128（年付 200/568/1499，额度 2×/5×/20×）。B 端则是按组织/按人/按 3 年服务包：钉钉 AI 助理专业版 ¥19,800/组织/年、专属版 ¥118,000/组织/年；有赞企微助手专业版 ¥15,800/年（30 员工 + 10 智能助手账号）；Wowoker 工作手机“送手机、收三年智能体服务费” ¥5,299（现场 ¥4,999）。**证据：强/中（官方页与媒体采访）。** [11][12][13]
12. **30–100 元/月只能承载“便宜默认模型 + 严格额度”。** 按 `deep-05` 的 2026-12-27 价格与 60 任务/月：DeepSeek-Flash 模型成本约 ¥58.6，扣 10% 其他直接成本后毛利约 -27%；GLM-5.3-Flash 约 ¥28.0，毛利约 +34%；再叠加 iOS 25% 抽成与 4.2% 退款会更差。**证据：中（模型与假设可复算，成功率/步数为假设，非 sujinn 实测）。** [28]
13. **不应作为标准的典型话术**：无解决率/无成本口径的“每结果 $X”；把 token 价当单位成本；把 ARR/估值倍数当效率；把公司自报的“解决率 76%”跨厂商比较；把“每席位已死”当现状；用“1 台设备 = 50 人劳动力”做成本基准；用“无限量”承诺。详见 §5。

## 1. 范围与方法

- **纳入**：按结果/按任务/按会话/按动作/按席位/按积分/ACU 的公开计价；失败、重试、人工接管、退款/补偿、渠道费；FinOps 的 AI 成本管理、showback/chargeback、单位经济；C 端/B 端中国价格；融资/估值报道中的收入与毛利。
- **不纳入**：模型 token 单价明细（见 `deep-05`）；App 备案、算法备案、未成年人等合规（见 `deep-08`）；组织行为与薪酬制度。
- **定义**：
  - “outcome/结果”是**合同定义**，不是技术上的“请求成功”；“success”在 sujinn 必须由独立验收器判定，不由模型自报。
  - “单位经济”是“一个业务单位的成本，用来显示该单位创造的业务价值”，需要把共享成本按使用量分摊；可扩展到外部许可、自建与人工。**这是 FinOps Framework 的定义。** [17]
  - “毛利”要说明口径：是否含模型推理、工具、人工、退款、渠道费、支付费；不同口径不可直接比。§2.4 专门比较。
  - “每成功任务成本”与“每发起任务成本”分开；前者用于定价底线，后者用于套餐额度。
- **检索**：2025-01 至 2026-12-28。价格以访问时点为准；公司自述、第三方估算、本人演算分别标注。未能取得的价格写“未能核实”。
- **限制**：未向厂商询价；未获取任何私有合同；未取得 RevenueCat 完整 PDF 方法与样本细节；FinOps/Zendesk 部分官方页 403，依赖搜索摘要；未对 sujinn 做真实任务实测。本文的 sujinn 建议是框架，不是已验证价格。

## 2. 市场定价与单位经济对照

### 2.1 每结果/每动作/每会话/每积分（全球）

| 厂商/产品 | 计价单位 | 公开价格与日期 | 失败/重试/人工/退款处理 | 证据 |
| --- | --- | --- | --- | --- |
| Fin（Intercom） | 按结果（resolution、procedure handoff、销售资格类等） | 聊天/邮件 $0.99/outcome；Voice $1.99；一个对话最多一次（2026-12）；销售类 outcome 另有价格（搜索摘要见 Qualification $9.99 等，未能以正文完整复核） | 只结果成功才计费；失败尝试、默认升级、客户要求人工、流程失败不计费；按配置的转人工流程计入；48 小时内未再求助算解决；48 小时内的解决可被扣回；48 小时后不可改 | 强（官方帮助页）[1][2] |
| Salesforce Agentforce | 按动作（Flex Credits）、按对话、按席位 | $500/100,000 credits；一个 action 20 credits = $0.10；对话 $2/段；销售/服务/现场服务 add-on $125/用户/月（不计量）；User License $5/用户/月 + Flex Credits（后两项为第三方对官方页的整理） | 按动作消耗即计费，不承诺“结果”；按对话预先购买；人工与结果责任仍在客户 | 强（官方页/帮助）；席位价为第三方整理 [3][27] |
| Zendesk | 按结果 | Conversational outcomes 起 $0.99；Operational outcomes 起 $0.15；Outcome Budget；Unlimited 无席位费（2026-11） | 只为 eligible outcomes 扣预算，报表可追到单个 outcome；无席位收费 | 中强（官方博客，页面 403，取搜索摘要）[5] |
| HubSpot | 按成功完成的任务 | Breeze Customer Agent $0.50/已解决对话；Breeze Prospecting Agent $1/推荐线索；2026-04-14 起 | “完成指派任务”才收费；具体“解决/合格”判定标准未在公告中细化 | 强（官方公告）[6] |
| Sierra | 按结果（议价） | 不公布单价；结果含问题解决、贷款发放、保险理赔、挽留订阅等；公司称“不为 usage/token 收费” | 事先约定每个结果的判定标准；升级到人工通常不收费；路由/问候类可改混合按量；失败通常不计费 | 中（公司原则，无价目）[7]；第三方 $1/解决为弱估算 [31] |
| Manus | 积分 + 订阅/席位 | Free $0（300 credits/日）；Pro $20/月含 4,000 credits；$40/月含 8,000；Team $20/席/月；年付 17% 折扣（2026-12） | credits 按动作消耗；不保证结果；电话（Cue）另购 | 强（官方）[8] |
| Devin | ACU | $2.25/ACU；Teams 含 250 ACU/月；Core 全按量（2026） | ACU 按行动、VM、等待、测试、仓库设置等计；失败/重试也消耗 ACU | 强（官方文档）[9] |
| Claude Code | token + 订阅 | 企业平均约 $13/活跃开发者/日、$150–250/开发者/月；90% 用户 <$30/活跃日（2026-12） | 按 API token 消耗；非结果计费；团队可设消费限制 | 强（官方文档）[10] |
| 公开的中国“每成功任务”客服价 | — | 本轮未取得可核实的公开价目；微信支付/支付宝 AI 付提供了任务支付与退款能力，但不是统一价目 | 支付宝建议任务状态机、按责任与消耗结算（见 §2.2） | 未能核实 [14] |

**读法**：
1. **Fin、HubSpot、Sierra、Zendesk 是“结果价”**；Salesforce 是“动作/对话/席位”混合，Devin/Manus 是“计算量/积分”，Claude Code 是 token。不要把它们统称为“按结果”。
2. Fin 给出了最清晰的排除项：客户主动转人工、默认升级、流程失败、纯问候均不计费；但“客户不再追问”也算解决（assumed resolution），因此仍是**判定规则**，不是客观成功。
3. Salesforce 的四层定价可按“谁对结果负责”理解（Runwise 整理）：员工辅助→按人且不计量；员工偶尔调用→按人 + 按动作；Agent 对外执行多步→按动作或对话；Agent 端到端交付→按结果（Fin）。这个切法对 sujinn 的 B 端套餐设计有直接参考价值。[27]

### 2.2 “每成功任务”怎么算，失败/重试/人工/退款怎么处理

**（1）公式与读法**

- 独立同分布重试模型下：`每成功任务成本 ≈ 单次尝试成本 / 一次通过率`。重试上限改变当月总成本和最终成功率，但在该简化模型中不改变“每成功任务成本”。`deep-05` 的公式给出同一结论：`K = E[C]/S = C/p`。
- 若计入工具、人工、退款和渠道，用全成本口径：
  `C_ops = (模型 + 工具 + 人工 + 基础设施) / 验证成功任务数`；`C_success = (C_ops × 成功任务数 + 退款/补偿) / 验证成功任务数`。
- 一个可复算示例（第三方，非 Fin 实账）：每次对话成本 $0.07、解决率 50% → 每个计费结果 $0.14；解决率 30% → $0.23。**这就是“$0.99/结果”背后的真实成本结构；低解决率会显著吃掉毛利。** [30]
- 结果价下，供应商承担所有失败尝试；按动作/按 token 计费则客户承担。这就是卖家偏好“按动作/按量”、买家偏好“按结果”的结构性矛盾。

**（2）失败**

- Fin：客户明确要求人工、默认/工作区升级、流程技术失败、纯问候、Fin 只问澄清问题且客户没回，均不计费；**流程失败也不计费**。[1]
- Salesforce：按 action 计费，不保证结果；失败的动作如果消耗了 action，仍可能被计费。[3]
- HubSpot：只在“完成指派的 task”时收费；但“完成”的定义需要合同/产品内判定。[6]
- 支付宝 AI 付建议：区分 `CREATED/RUNNING/SUCCEEDED/PARTIAL_SUCCESS/BUSINESS_FAILED/SYSTEM_FAILED/CANCELLED/REFUNDED`；**不能用 HTTP 200、模型返回文本或 Agent 停止运行当作成功**，应按可验收的交付物（文件生成、接口写入、用户收到）判定。[14]

**（3）重试**

- Fin：同一对话内多步、多次动作只计一次 outcome；即**对话内重试被吸收到单次计费**，但 token/工具成本仍发生。[1]
- 支付宝：每次 `attempt_id` 单独计量；重试可能再次消耗模型/工具；应设“重试是否收费”规则、幂等键与结果回查，避免重复支付/重复发送；可将价格拆成“基础执行费 + 成功交付费 + 第三方成本上限”。[14]
- 对 sujinn：内部账本必须按 attempt 记成本，外部套餐对重试设上限；不能因为“按结果收费”就忽略重试成本。

**（4）人工接管**

- Fin：**默认/工作区规则触发的升级不收费**；但企业按预先配置的 process 要求 Fin 转人工/转工作流，属于计费的 procedure handoff。意思是：人工本身不在 Fin 的 outcome 价里，但“被设计成结果的转接”可以收费。[1]
- Sierra：升级到人工“多数情况下不收费”；人工成本由客户自己的坐席承担。[7]
- FinOps TCA 明确把 delivery labor 放进 Product TCA；2026 年 28% 的 FinOps 团队已管理或计划管理人工成本。**任何“人工接管不计成本”的毛利都是虚高的。** [15][16]
- 对 sujinn：若由团队/客服做人工接管，按“分钟 × 全负担时薪”计入；对外可在“失败/人工”规则中说明是否收费，但内部必须算。

**（5）退款/补偿**

- Fin：48 小时窗口内客户继续求助可扣回，之后 outcome 固定；一个对话永不多次收费。[1]
- 支付宝：平台/模型网关/网络故障、重复扣款、未产生有效结果 → 免服务费并退款/补偿；用户侧错误（参数、余额、授权过期、主动取消）→ 通常不退已发生且明示的资源成本；部分成功 → 按可验收步骤结算；每天对账“支付成功订单、任务终态、计量明细、退款/补偿”。[14]
- 支付宝也强调“模型平台解决推理供给，支付系统解决授权与结算，二者不要混为一个成功信号”。对 sujinn 就是：**任务验收账 ≠ 支付账 ≠ 用量账**。[14]
- 消费订阅：App Store 退款按平台流程，开发者需按退款率计提。RevenueCat 2026：AI 应用中位 4.2%，峰值 16%；生产力类 4.1%。**建议首版按 5% 计提、按 10–16% 做压力测试。** [25]
- “退款率”在不同渠道/品类不同；北美约 3.4%、IN/SEA 中位 7.7%（RevenueCat 2026），不能套用单一数。**证据：中。** [25]

### 2.3 按席位/订阅/额度与中国价格带

**（1）全球订阅/席位参照**

| 产品 | 价格 | 计费逻辑 |
| --- | --- | --- |
| ChatGPT | Go $8/月；Plus $20/月；Pro 起 $100/月（3 档额度；2026-12） | 订阅 + 使用额度；Pro 每月最高 $500 API 额度（官方）[32] |
| Claude Code | 企业平均 $13/活跃开发者/日、$150–250/月（官方） | token 消耗为主；非结果计费 [10] |
| Manus Team | $20/席/月（年付 17% off） | 每席含 Pro 能力，另有 credits |
| Salesforce | add-on $125/用户/月（不计量）或 User License $5/用户/月 + Flex Credits | 按人 vs 按量并存的典型 |
| Zendesk | Unlimited 无席位费，Outcome Budget 按结果 | 主动放弃席位底座 |

**（2）中国 C 端（官方/可信媒体，2026-12）**

| 产品 | 月付 | 年付（折月/总价） | 额度与差异 |
| --- | --- | --- | --- |
| Kimi | ¥49 / 99 / 199 / 699 / 1399（Go/Plus/Pro/Max/Ultra） | 折月 ¥39 / 79 / 159 / 559 / 1119；年总价 468/948/1908/6708/13428 | Agent 额度：Go“更多”、Plus 2×、Pro 4×、Max 14×、Ultra 28×；Plus 起含 Kimi Code（Pro 起含高速版）[11] |
| 豆包专业版 | ¥68 / 200 / 500 | 年付 688/2048/5088；学生 ¥38/月 | 标准/加强/高级；含办公任务、视频等；办公任务模式含本地/浏览器/Skills/定时任务 [12][28] |
| 千问办公助理 | ¥19 / 49 / 128 | 年付 200/568/1499 | 三档均可用 Qwen 旗舰；额度 2×/5×/20×；支持本地/云端、Skill/连接器、交付文件 [12] |
| DeepSeek | “将向普通用户收费”成为话题（2026-12） | 未核实正式价目 | 基础免费仍存；官方确切人民币档位未能核实 [12] |

**（3）中国 B 端/组织/工作手机**

| 产品 | 单位 | 公开价格 | 备注 |
| --- | --- | --- | --- |
| 钉钉 AI 助理 | 组织/年 | 专业版 + AI 助理 ¥19,800/组织/年；专属版 + AI 助理 ¥118,000/组织/年 起；专有版定制 | 官方页面；按组织不按任务 [13] |
| 有赞企业微信助手 | 组织/年 | 专业版 ¥15,800/年，含 30 员工账号 + 10 智能助手账号（智能助手含会话存档） | 2026-03-10 生效；按账号包 [13] |
| 企业微信会话存档 / 数据与智能专区 | 人/年 | 用户引述“原生服务版 900 元/人/年”“数据与智能专区 300 元/人/年” | 来自开发者社区问题，**未在官方价目页复核**；可作为“按人合规成本”量级 [13] |
| Wowoker 工作手机 | 设备/3 年 | “手机不卖了，送手机”；只收三年智能体服务费，¥5,299/3 年（现场 ¥4,999） | 8 家企业、预订超 1 万台；服务费，不靠 token；硬件成本由服务包覆盖 [13] |
| 个人工作手机协议/设备 | — | 本轮未取得可比公开价 | 工作手机通常含设备、MDM、通信存档；价格不透明 |

**（4）成本结构关系**

- C 端 30–100 元档已经是“低档位 + 额度倍数”；年付折月通常低 12–20%；增额靠 2×/4×/14× 等配额，不是无限量。经济日报 2026-12-25 直接指出：包月制容易让收入与算力消耗脱节，少数重度使用者成本可能高于其缴费；靠消费者会员填平训练/推理投入不现实，产业端空间更大。[12]
- 叠加模型成本后，50 元档很紧：`deep-05` 的 60 任务/月、DeepSeek-Flash 模型成本 ¥58.6，扣 10% 其他直接成本后约 -27%；若再扣 iOS 25%（50 元实收 37.5 元）与 4.2% 退款，几乎无法覆盖。GLM-5.3-Flash 模型成本 ¥28.0 才有 +34% 的模型层毛利（均未计人工、渠道；以实际成功率和缓存命中率为准）。**结论：C 端默认模型必须便宜；旗舰模型只做复杂规划/升级包/企业版。** [28][26]
- B 端的价值锚是“替代人力”而非 token：Wowoker 用“3 年人力成本 20 万+ vs 服务包 5,000 元”讲价值；其创始人同时说 token 价格当前很低（医美客户每天 100–200 万 token，仅几元钱），真正看重技术服务费和长期服务收入。**这说明：token 成本在 B 端工作手机总成本里可能只占小头，硬件、交付、服务、合规、销售才是大头；不能因 token 便宜就忽略全成本。** [13]
- 渠道费：App Store 中国大陆 25%（符合条件 12%），微信支付标准 0.6%；Android 商店实际抽成本轮未取得统一官方费率（deep-05 按 30%/50% 做敏感度，需商务确认）。**C 端要特别谨慎，B 端直签可避开 25–30% 的应用商店抽成。** [26][28]

### 2.4 收入、毛利与估值报道的读法

| 公司/事件 | 收入/毛利（公开） | 估值/交易 | 读法 |
| --- | --- | --- | --- |
| Fin（前 Intercom） | 公司 ARR 超 $400M；解决率 76%（公司口径）；Fin 财务负责人称上线初期毛利为负、解决率三成多，升到六成多改善 | Salesforce 2026-06 签约为约 $3.6B，9 月完成；约 9× ARR | 结果价 + 高增长支撑估值，但“解决率”定义与毛利口径由公司掌握；不是“按结果=高毛利”的证明 [21][27] |
| Sierra | 2026-11 ARR 超 $400M（两年半）；不公布单价；按结果议价 | 2026-11 融资 $1.75B，估值 $30B（约 75× ARR） | 结果价可按客户价值定价，但价格不透明、无法横向比价；高倍数反映增长与叙事，不是单位成本效率 [7] |
| Salesforce | Q2 FY2027 Agentforce ARR 超 $1.5B；AI & Data ARR 接近 $4B；AWU 3.2B（+97% QoQ，累计 7B）；公司季度收入 $11.35B（+11%） | — | Agentforce ARR 口径从 Q2 起纳入 Slackbot/Headless 360；AWU 是产出量而非收入；无法从披露区分席位与用量收入 [4][27] |
| Anthropic | 2026 Q3 收入 $17.0B（环比 +47%）；算力毛利 42%（Q2 52%）；9M 收入 $33.2B（13×）；9M 按量收入占 79%；算力与基础设施承诺 $895.4B | 拟 IPO（2026-11 S-1/A） | 即使是最热模型公司，含算力的毛利也只有 42%；不同毛利口径会显著改变结论 [22] |
| OpenAI | 2025 年毛利约 33%（2024 约 40%）；推理成本约 $8.4B；2026 年约 39% 属未确认；长期目标 60%+（2030） | 未上市，无审计报表 | 私密文件转引，仅供量级；不同“毛利”口径差异很大 [23] |
| AI 应用整体 | Growth Unhinged 2026：AI 功能目标毛利中位 50%；54% 表示定价首看内部成本与毛利；Bessemer 给 50–60% vs SaaS 80–90% | — | AI 不是“更贵的 SaaS”；20 个点的毛利差会改变折扣、免费层、重度用户和 CAC 规则 [19][20] |
| 消费者留存 | 美国 2026-04 付费渗透 2.9%；12 个月留存 20–45%；Netflix/Spotify 约 70%；仅 9% 付费用户同时订阅 2 个以上主流 AI | — | 不能按“高留存”做收入模型；按 cohort 实测；中国 9.8% 订阅付费率与 30–100 元带是另一口径 [24][28] |
| 退款 | AI 应用退款中位 4.2%；峰值 16%；生产力类 4.1% | — | 计入毛利率与现金流；不能假设 0 [25] |

**读法**：
- **“ARR”“估值/收入倍数”“公司口径毛利”都不能直接当单位经济。** 要么缺成本口径（是否含推理/人工/渠道），要么缺口径稳定性（产品定义/并购/口径变更）。
- 如果要对外引用行业数字，优先用 SEC/上市公司披露（Anthropic、Salesforce），其次用官方定价/帮助页；私密文件转引（OpenAI）只作背景，不作承诺。
- 中国市场公开收入/毛利数据更少；本轮未取得中国 AI 助手业务的可靠毛利数据。**未能核实。**

## 3. FinOps/单位经济框架

### 3.1 FinOps Framework 的四个能力（可直接映射到 sujinn）

- **Understand**：成本分配（Allocation）、数据分析和 showback。先用标签/账本把成本对应到产品、客户、任务、环境；先 showback（可见）、再 chargeback（内部计价）——FinOps 的推荐顺序是先让团队看见成本，再对齐组织分摊，最后才做收费。[17]
- **Quantify**：预测（Forecasting）、预算（Budgeting）、基准（Benchmarking）、单位经济（Unit economics）。单位经济的做法：识别“一个业务单位”（如一个销售交易、一个用户）→ 映射支撑它的资源 → 用使用量数据分摊共享基础设施 → 得到单位成本；成熟后把外部许可、自建、人工也纳入。[17]
- **Optimize**：缓存/批处理/模型路由/模型选择；GPU 合理选型、按需/spot、多租户检索；以评估集（eval）为护栏。[17]
- **Manage**：发票与 chargeback（内部结算）、费率优化、预算系统联动。Chargeback 需要财务工具、分摊策略与利益相关方同意；先把 showback 做好再上 chargeback，避免“收了钱但算不清”。[17]
- AI 特点：2026 年 98% 的 FinOps 团队管理 AI 支出；管理 AI 与“用 AI 管理”都是议程；28% 已在管理或计划管理人工成本；FOCUS 是跨云/跨模型归一化的标准，2026 年 68% 的大额支出团队已用或试用。[15]
- **对 sujinn**：首版不需要专门 FinOps 工具；按 Azure 小团队建议，标签（costCenter/tenant/workload/env）+ 每周成本看板 + 预算告警 + 每租户限额即可，月支出到 $50k 再考虑专用工具。**证据：中（微软官方指南，适合早期团队）。** [17]

### 3.2 TCA 与 VEST：可用的“成本—价值”模板

- **TCA（2026-11-18，FinOps 工作组草案）**：
  1. 对每条“买 AI 的路径”（token/API、席位、自建等）按期间构建 **fully loaded rate**：所有成本池 ÷ 该路径交付的单位数；成本池含直接用量/容量、共享基础设施、人工、平台供给、闲置与承诺浪费。[33]
  2. 分配：`费率 × 用量` 分给产品。
  3. Product TCA：按三个驱动汇总——**产品运行时、构建与维护、团队 agents/assistants**——再加产品专属成本：邻近软件、模型训练、审计、数据与管道、人工复核、交付人工。最后算成本/结果与 ROI。
  - 这比“月 token 账单”更接近真实成本；但它是工作组文稿/建议，不是强制标准，且需要成熟的成本池与分摊政策。[16]
- **VEST 0.3（Tokenomics Foundation，2026-12-10，草案）**：FOCUS 对齐，用 `CostAndUsage → Telemetry → Task → Outcome → Value` 五层数据连接；计算成本到价值 KPI 时，CostAndUsage 含基础设施与模型，人工、SaaS、数据许可除非落在 CostAndUsage，默认不算；席位许可的发票应落进 CostAndUsage。它适合定义“任务—结果—价值”的字段体系，但不能替代财务总账。[18]
- **FinOps 的 Token Economics 文章**：token 是计算单位而非价值单位；要“计量—归因—连接业务结果”；跨供应商比较需要 FOCUS 归一化；CFO 视角要关注治理、拐点和隐藏成本（共享、闲置、模型切换、人工）。**对 sujinn：把“token 账本”与“任务账本/结果账本”分开建，再按 task_id 关联。** [16]
- **可选模板（适合 sujinn 的简化版）**：
  - 任务账本：`task_id`、`task_family`、`user/tenant`、`plan`、`state`、`attempt_id`、`verifier_result`、`交付时间`。
  - 用量账本：每次调用的模型、输入/缓存/输出/思考 token、工具调用、人工分钟、重试次数。
  - 成本账本：月内各成本池（模型、工具、人工、基础设施、退款、渠道）按共享规则分摊。
  - 结果账本：`verified success`、`partial success`、`failed`、`cancelled`、`refund`；以及价格/收入。
  - 月度输出：按任务族/套餐/客户的 `cost per verified success`、毛利、退款率、人工率、重试率；周度输出工程领先指标。

### 3.3 成本优化与治理（AI 特有四类杠杆）

- **缓存**：prompt caching（稳定前缀，Azure 对 ≥1,024 token 的重复前缀自动折扣）、semantic cache（余弦相似度约 0.95 以上可复用）、output cache；系统提示与工具定义保持稳定。**按 `deep-05`，这是 agent 成本第一杠杆。** [17][28]
- **批处理**：Batch API 相对实时 50% 折扣（最多 24 小时），适合 embedding、评估、离线摘要；对用户实时任务不适用。[17]
- **路由**：规则或学习型路由，把 60–80% 流量送到便宜模型；Azure 指南称这一模式常可降 60–80% 推理成本而无明显质量损失；**但必须用 eval 守住质量**。[17]
- **模型选择**：每季度重评；价格与能力变化快；不要用半年前的价目定全年。[17]
- **治理**：预算告警 50%/80%/100%；每 IP/每 API key 和每租户限流；每次 prompt/模型/路由变更前跑 10–50 题 eval；一次只上线 1–2 个杠杆并观察 7–14 天；把成本指标与错误告警放同一个渠道。[17]
- **质量护栏**：每次成本优化都要同时看 eval 分数、p95 延迟、失败/人工接管率；不能只看降本。**证据：中（官方指南；具体收益依赖实现）。** [17]

## 4. 对 sujinn 成本评估标准的建议

### 4.1 先定“任务”和“成功”的定义（所有指标的前提）

- **计费/考核单位**：建议以“已验证成功任务”为北极星，但账单可以按“任务额度/积分”售卖。必须同时记录“发起的任务”“尝试（attempt）”“成功交付”“部分成功”“失败/取消/退款”，不能只记一个成功标记。
- **成功判定**：采用独立验收器/检查清单（deep-06 已有模板），不由模型自报；验收证据至少包括文件、接口回执、用户确认、外部状态之一。与支付宝的状态机一致：`CREATED → RUNNING → SUCCEEDED / PARTIAL_SUCCESS / BUSINESS_FAILED / SYSTEM_FAILED / CANCELLED / REFUNDED`。[14]
- **三种账**：任务/用量账（工程）、订单/支付账（财务）、结果/验收账（产品）；每日对账，至少核对“支付成功但无任务”“任务成功但未结算”“退款成功但余额未回退”。**这是防止“每成功任务”变成人工口径的基础。** [14]
- **建议字段**：`task_id, order_id, attempt_id, user_id, tenant_id, plan_id, task_family, model_route, state, verifier_result, human_minutes, refund_amount, channel_fee, cost_lines`。

### 4.2 财务层（对外定价与月度考核）：全成本、按成功任务

**成本池（建议全部纳入月度 COGS/成本标准）**：

| 成本池 | 具体内容 | 归集方式 | 对 sujinn 的特别提醒 |
| --- | --- | --- | --- |
| 模型/记忆 | 输入、缓存命中/写入、输出、思考 token、embedding、记忆抽取与维护 | 按 `task_id/attempt_id` 逐笔；共享 prompt 按用量分摊 | 缓存写入/存储、思考 token、记忆破坏缓存也要计；不要只看输入价 |
| 工具 | 搜索、OCR、文件解析、浏览器/VM、短信/OTP、第三方 API | 按调用/成功任务；失败调用也发生成本 | 工具费可能不会被模型账单体现；要单列 |
| 人工 | 人工接管/复核/客服/投诉/申诉/交付支持；招聘/培训可放固定成本 | 分钟 × 全负担时薪（工资+社保+管理分摊）；按任务或按客户分 | TCA 与 FinOps 都强调人工；违约/人工处理也是成本 |
| 基础设施/本地 | 云、存储、带宽、沙箱、同步；设备折旧（仅当公司提供） | 按用量/租户分摊；本地设备时间可只做工程护栏 | 用户自带手机时无现金设备成本，但耗电/发热/型号兼容是工程成本；若卖“工作手机”，设备折价必须进财务层 |
| 退款/补偿 | 实际退款、补偿额度、平台故障免单、恶意退款 | 按月实际 + 按收入比例计提（建议 5% 起，10–16% 压力测试） | 渠道退款/手续费是否退还以协议为准；退款率不能按 0 |
| 渠道/支付 | App Store 25%（符合条件 12%）、Android 商店（待核实）、微信/支付宝 0.6%、税务 | 按流水/渠道；单独列示，不进“模型成本” | iOS 25% 会直接改变 50 元档可行性；B 端直签优先 |
| 获客/销售 | 投放、内容、KOL、销售薪酬、佣金 | CAC 按 cohort/渠道；销售费用按合同期间 | 不能混入 COGS 后再说“毛利高”；CAC 回本期另算 |
| 固定/闲置 | 预付费额度未用、闲置 GPU/VM、订阅工具未用 | 按实际使用分摊，闲置于管理报表单列 | 这是 FinOps“闲置与承诺浪费”；首版也应有可见性 |

**建议口径与指标**：
- **主指标**：`成本/已验证成功任务`；按任务族、套餐、客户、渠道、cohort 分别出。
- `C_ops = (模型 + 工具 + 人工 + 基础设施)/验证成功任务数`（不含退款、渠道、CAC）；`C_success = (C_ops × 成功任务数 + 退款/补偿)/验证成功任务数`（含退款的管理口径）；渠道费、CAC 在毛利/贡献毛利以下单列。
- **计划毛利**：`（净收入 - C_ops）/ 净收入`；净收入 = 收单金额 × (1 - 渠道费率) × (1 - 退款率)（近似）。若改用含退款的 `C_success` 作成本，则净收入只扣渠道，二者不能同时扣退款。
- **定价底线**：`P ≥ C_ops / [(1 - g)(1 - c)(1 - r)]`；若使用含退款的 `C_success`，则 `P ≥ C_success / [(1 - g)(1 - c)]`。g 为目标毛利、c 为渠道费率、r 为退款率。**用目标毛利中位 50% 做设计目标、30% 做渠道后的最低护栏（本报告建议，不是行业承诺）；实际由试销决定。**
- **C 端示例（仅压力测试）**：50 元/月，iOS 25% + 退款 4.2% → 净收入约 35.9 元；若 60 个任务模型成本已 58.6 元，模型层即亏损，更不用说人工/工具。**因此 30–50 元档只能用更便宜的默认模型、限制任务数/重试，或把复杂任务做成升级包；不要把旗舰模型设为默认。** [28]
- **B 端**：按组织/席位 + 任务额度（混合）；“工作手机”类可按设备 3 年服务包，但设备、交付、支持、合规都要入成本；不能只看 token。Wowoker 的 3 年 ¥5,299 是公司定价，不是行业基准，且其设备成本由服务包覆盖。[13]
- **退款计提**：首版 5%；若实测 8%+，重做定价/风控。AI 应用中位 4.2% 是外部参照，不是 sujinn 预测；若走 App Store，需按平台退款流程并考虑手续费。[25][26]
- **人工**：以“人工分钟/100 任务”为计划级限额，超过则降级/限流/转更便宜模型；把人工成本按完全负担时薪计入，而不是“同事顺手帮一下”。

### 4.3 工程层（周度、领先指标）：token/设备与效率

- **模型用量**：每次调用输入/缓存命中/缓存写/输出/思考 token；每任务平均步数；每步上下文；模型路由占比；重试次数；失败原因。
- **质量/效率**：一次通过率、最终成功率、独立验收通过率、人工接管率/分钟、每成功任务成本、每活跃用户成本、p95 延迟。
- **缓存**：命中率（按厂商实际折扣算节省）；固定前缀占输入比；工具 schema 大小；记忆注入是否破坏前缀；避免只报“命中率”不比折扣（deep-05）。
- **本地设备**：CPU/GPU 时间、内存峰值、存储、流量、耗电/发热、崩溃；end-to-end 延迟、离线可用性。**本地设备成本对 sujinn 是“用户价值/体验指标”而非现金成本；对外不能拿“零 token”掩盖用户耗电与失败重试。** 若未来卖工作手机/企业设备，则设备折旧、通信、MDM 进财务层。
- **护栏**：eval 分数降幅阈值、每任务/每用户 token 与金额上限、每租户限流、重试上限（建议简单 1 次、中等 2 次、复杂 3 次，deep-05 建议）、人工接管上限、缓存不命中告警。
- **工程层不直接当对外价格**：用户不理解 token，也不应为“模型贵”付费；对外单位是任务/额度/席位/结果。工程层用于选模型、定额度、做预算和告警。

### 4.4 对外定价 vs 对内考核：分别看什么

| 目的 | 计价/考核单位 | 主要指标 | 频率 | 不要用 |
| --- | --- | --- | --- | --- |
| 对外定价（C 端） | 订阅 + 任务额度/积分；可加升级包 | 付费转化、价格测试、退款率、续费/留存、每任务价格、额度核销率、客服/人工成本 | 月度/cohort | token 单价、模型名、内部成本表；不要“无限量” |
| 对外定价（B 端） | 按席位/组织 + 任务额度；工作手机可按设备 3 年服务包 | 客户价值（替代工时/风险）、SLA、验收率、人工服务分钟、合同续约、退款/赔付 | 按合同/季度 | token 转售、承诺“100% 成功”；不把公司营销数字当 SLA |
| 对外结果价（仅限窄任务） | 已验证结果 | 结果定义、判定证据、排除项、争议率、解决率、失败尝试成本、每月预算上限 | 试点 4 周影子账单 | 先大规模上线；一个对话多次计费；只按“模型说成功” |
| 对内考核（经营） | 已验证成功任务、套餐/cohort | `C_success`、计划毛利、贡献毛利、CAC 回本、12 个月留存、退款率、人工成本占比、渠道费占比 | 月度 | 只看 ARR/GMV；只看模型账单 |
| 对内考核（工程） | 任务/attempt/模型/设备 | token/步、缓存命中、重试率、一次通过率、工具调用、本地 CPU/耗电、延迟、eval | 周度 | 用降本替代质量；只看平均不看长尾 |
| 内部管理（FinOps） | 成本池/团队/产品/租户 | showback 可见性、预算偏差、预测误差、闲置/承诺浪费、分摊争议 | 月度 | 一开始就全公司 chargeback；人工分摊拍脑袋 |

### 4.5 落地顺序（建议 90 天）

1. **第 1–2 周**：定义任务状态与成功验收；在任务/用量/支付三本账上打标签（tenant、plan、task_family、model、env）；拿 30–50 个真实任务跑基线（deep-00 建议的样本量级）。
2. **第 3–4 周**：只做 **showback**：按任务族/套餐出 `C_success` 与失败/重试/人工分钟；不向用户暴露 token，不急于 chargeback。用 FinOps 的单位经济/成本分配思路，但先手工/脚本。
3. **第 2 个月**：把人工、退款、渠道、工具、基础设施纳入全成本；跑价格压力测试（30/50/100 元 × 任务数 × 模型）；设预算告警 50/80/100%、每用户/每租户限额、重试上限；输出“30–50 元档能否覆盖”的结论。
4. **第 3 个月**：再考虑对 B 端按租户/席位做内部 chargeback 或账单；对外只跑一个主计价单位（任务/额度/席位），不要同时上多套。若试结果价，先做 4 周影子账单，再决定是否写进合同（Runwise 的试点框架可参考：结果规则、200 段人工标注、20–40 账户、影子账单、异议率与单位成本护栏）。[27]
5. **持续**：月度对账（支付/任务/计量/退款）；每季度重评模型价与路由；每半年复评定价单位。**价格与模型的变更都跑 eval 与成本回归。** [17]

## 5. 争议、营销话术与不应作为标准的数字

| 说法/做法 | 为什么不能当标准 | 应改成什么 |
| --- | --- | --- |
| “我们每个结果 $0.99，很便宜” | 未给解决率、失败尝试成本、人工/退款/渠道；Fin 上线初期毛利为负、解决率三成多；结果价可能比想象贵 | 报 `每次尝试成本 / 解决率`；报失败率与成本分布；用影子账单验证 |
| “按结果付费 = 零风险/必然更公平” | 结果定义由厂商写，客户“不再追问”也算解决；Sierra 不公布单价；Zendesk 两年改了三次计价；2026 年 230 家受访公司中只有 5% 以结果价为主 | 结果可核对、可申诉、有预算上限；混合定价；先试点，不承诺“零风险” |
| “希望消除席位费”/“席位已死” | 2026 年 230 家受访公司中混合价 37%、固定/席位仍 42%（预计 3 年后 8%）；仅 9% B2B 买家认为按席位最公平，57% 要按量/按任务 | 用混合（席位底座 + 用量/结果）；按客户工作形态选主单位，不要一次上四套 |
| “AI 毛利 80–90%” | AI 目标毛利中位 50%（SaaS 70–80%）；Anthropic 含算力毛利 42%；OpenAI 2025 报道约 33% | 对比时必须说明口径；C 端复杂任务按 50% 目标毛利压力测试 |
| “token 价很低，所以单位成本低” | token 常只占 AI 账单 30–60%（Azure），工具、跳数、重试、人工、渠道、退款常被忽略；工作手机案例中 token 成本小但硬件/服务成本大 | 用 TCA/VEST 的全成本；把 token 当工程驱动而非成本结论 |
| “ARR × 倍 = 单位经济好” | Fin 约 9×、Sierra 约 75× 是增长/叙事定价；Agentforce ARR 口径变更；AWU 不是收入 | 看 `cost per success`、毛利、留存、CAC 回本；融资数字只作背景 |
| “我们的解决率 76%/成功率 90%” | 公司口径、样本与判定不同；Fin 的“解决”包含客户不再追问；无跨厂商可比性；“1 台=50 人”是销售类比 | 用独立验收、同任务集、同预算、预注册评测；对外承诺要绑定 SLA 与验收条件 |
| “无限量/包月最省” | 用户越多越亏；重度用户成本可能高于月费；包月收入与算力消耗脱节；经济日报直接点名 | 额度倍数 + 硬上限 + 升级包；重度用户单独限速/确认；跨渠道定价 |
| “按 token 售卖就是公平” | 用户无法预判任务 token（同一请求 $0.001→$0.40）；C 端不接受 | 用任务/额度；B 端 API 才可能按量；必须提供预算上限/告警 |
| “退款/人工/渠道不用算” | AI 应用退款中位 4.2%，最高 16%；Apple 25%；人工在 TCA 中；Fin 人工转接规则复杂 | 退款计提、人工分钟账、渠道费单独列；每月对账 |
| “中国 C 端有 30–100 元付费带，所以可做无限量” | 30–100 只是付费者的价格带（44.7%），整体付费率 9.8%；模型成本可吞掉 50 元档 | 配额/分级/年付；优先 B 端或低成本模型；不要用 30 元档承诺复杂任务 |
| “别国 $0.99/结果，中国也可照搬” | 本轮见到的中国办公/工作手机公开价目多按订阅、组织、席位、服务包；未找到可核实的“按成功任务”公开中国价目；支付与退款基础设施（Alipay AI 付）尚在建设 | 先做订阅 + 额度 + B 端席位/服务包；结果价只做影子试点；询价 |

**不可复现的数字清单**（建议直接列入标准文档“禁止引用”）：
- 任何未给出分母/分子、成功定义、时间窗的“成功率/解决率/节省 X%”；
- 任何只含模型 token、不含工具/人工/退款/渠道的“每任务成本”；
- 把“公司自报 resolution rate”与其他厂商比较；
- 把第三方估算（如 Sierra ~$1/解决）当官方价；
- 把“单设备替代 N 人”“AI 用户越多越亏”当精确事实而非情景；
- 把“ARR/估值/融资额”当单位经济证明；
- 把“无限量”作为可承诺的产品设计；
- 把“结果价”作为所有任务的通用定价（任务周期几周、归因争议大的工作不适合）。

## 6. 来源清单

**官方定价/帮助/公告**

1. Intercom Help, “Fin AI Agent outcomes”（2026-12；含每个对话最多一次、48 小时、Voice $1.99、失败不计费等）— https://www.intercom.com/help/en/articles/8205718-fin-ai-agent-outcomes
2. Intercom Pricing（2026-06-12）— https://www.intercom.com/pricing ；Intercom for Startups（含 Fin qualifications；2026-11）— https://www.intercom.com/early-stage
3. Salesforce Agentforce Pricing — https://www.salesforce.com/agentforce/pricing/ ；Salesforce Help “Agentforce Pricing”（2025-05-19）— https://help.salesforce.com/s/articleView?id=004811240&type=1 ；Flex Credits Rate Card（2026-12-02）— https://www.salesforce.com/en-us/wp-content/uploads/sites/4/assets/pdf/Flex-Credits-Rate-Card-12.2.26.pdf
4. Salesforce, “Salesforce Delivers Record Second Quarter Fiscal 2027 Results”（2026-08-26）— https://investor.salesforce.com/news/news-details/2026/Salesforce-Delivers-Record-Second-Quarter-Fiscal-2027-Results/default.aspx ；Agentforce ARR/AWU 口径与估值分析 — Runwise, 2026-09-26 — https://runwise.co/corporate-innovation/genai/273352/
5. Zendesk, “Introducing Zendesk Outcome AI Platform: AI-First Pricing”（2026-11-12）— https://www.zendesk.com/sg/blog/product-news/outcome-ai-platform/ ；Zendesk, “We changed AI pricing three times before we had it right”（2026-11-18）— https://www.zendesk.com/se/blog/zendesk-insights/innovation/ai-pricing-evolution/ （两页本环境 403，数字取自官方页搜索摘要）
6. HubSpot, “Customer Agent and Prospecting Agent: Now you pay when the task is complete”（2026-04-13）— https://www.hubspot.com/company-news/hubspots-customer-agent-and-prospecting-agent-now-you-pay-when-the-task-is-complete
7. Sierra, “Outcome-based pricing for AI agents”（2024-12-10）— https://sierra.ai/blog/outcome-based-pricing-for-ai-agents ；Sierra, “Building the digital front door / Series F”（2026-11-23）— https://sierra.ai/de/blog/series-f-30b
8. Manus Help, “What is the current membership pricing for Manus?”（2026-12-17）— https://help.manus.im/en/articles/11711111-what-is-the-current-membership-pricing-for-manus
9. Devin Docs, Billing（ACU $2.25；Teams 250 ACU/月；2026 访问）— https://docs.devin.ai/admin/billing
10. Claude Code Docs, “Manage costs effectively”（2026-12-10）— https://code.claude.com/docs/en/costs
11. Kimi, “Kimi K3.2 Flash 价格：会员方案与 API 费用”（2026-12-22）— https://www.kimi.com/resources/kimi-k3-2-flash-pricing
12. 经济日报《大模型收费这笔账怎么算》（2026-12-25）— http://www.ce.cn/xwzx/gnsz/gdxw/202612/t20261225_3341499.shtml ；千问办公助理定价 — 36氪/智东西（2026-08-11）— https://eu.36kr.com/zh/p/3934410454957193 ；豆包专业版定价（2026-06-24，见 deep-08）
13. 钉钉 AI 助理价格页 — https://page.dingtalk.com/wow/dingtalk/default/dingtalk/I0HfYX4QStBIpLgxnZQe ；有赞企业微信助手收费标准（2026-12-01）— https://www.youzan.com/wenwen/questions/wecom-assistant-pricing ；企业微信开发者社区关于会话存档/数据与智能专区（2026-11-24）— https://developer.work.weixin.qq.com/community/question/detail?content_id=16935026908165010574 ；《中国经营报》Wowoker 报道（2026-11-17）— https://www.163.com/dy/article/LBUNBL2S05199NHJ.html
14. 支付宝 AI 付：《Agent任务失败要不要扣费？支付与计费排查》《Agent Pay按任务计费中断了，费用该如何处理？》（2026-10-25）— https://aipay.alipay.com/article/6686 ；https://aipay.alipay.com/article/6323
15. FinOps Foundation / Linux Foundation, “State of FinOps 2026”（2026-02-19）— https://www.linuxfoundation.org/press/state-of-finops-survey-ai-value-and-skills-top-priorities-as-finops-matures-across-technology-value-98-manage-ai-90-saas-64-licensing-48-data-center-1

**FinOps/单位经济**

16. FinOps Foundation, “AI FinOps”（2026-12-02）— https://www.finops.org/topic/ai-finops/ ；“The Total Cost of AI (TCA) and per Product TCA”（2026-11-18）— https://www.finops.org/wg/total-cost-of-ai-tca/ ；“Token Economics: The Atomic Unit of AI Value”（2026-05-10）— https://www.finops.org/insights/token-economics-the-atomic-unit-of-ai-value/ （本环境 403，按官方页搜索摘要与 Microsoft 文档引用）
17. Microsoft Learn, FinOps Framework：Unit economics（2025-04-02）— https://learn.microsoft.com/en-us/cloud-computing/finops/framework/quantify/unit-economics ；Reporting and analytics（2025-04-02）— https://learn.microsoft.com/en-us/cloud-computing/finops/framework/understand/reporting ；Invoicing and chargeback（2026-04-01）— https://learn.microsoft.com/en-us/cloud-computing/finops/framework/manage/invoicing-chargeback ；Optimize cost for AI workloads on Azure（2026-05-20）— https://learn.microsoft.com/en-us/startups/build/ai/ai-cost-optimization
18. Tokenomics Foundation, “Value Evidence for Spend and Telemetry (VEST) Schema v0.3”（2026-12-10）— https://www.tokeneconomics.com/projects/vest/schema/ （本环境 403，按官方页搜索摘要）
19. Kyle Poyar / Growth Unhinged, “The state of B2B monetization in 2026”（2026-05-13）— https://www.growthunhinged.com/p/the-state-of-b2b-monetization-in-2026 ；OpenMeter/Kong 摘要（2026-09-16）— https://openmeter.io/blog/monetization-benchmarks-2026
20. Bessemer Venture Partners, “AI Pricing & Monetization Playbook 2026”（2026-02；本环境只取得公开摘要）— 见 https://github.com/hamishfromatech/my-personal-skills-library/blob/HEAD/monetization-and-revenue/bessemer-ai-pricing-playbook-2026/SKILL.md ；G2 2026 AI Agents 报告（1,019 名买家；经 SaaStr 转引，2026-10-16）— https://www.saastr.com/g2s-2026-ai-agents-report-only-9-of-buyers-think-seat-pricing-is-fair-57-want-usage-based-and-74-will-shop-you-at-renewal/
21. Salesforce 收购 Fin 新闻稿（2026-06-15）— https://www.salesforce.com/news/press-releases/2026/06/15/salesforce-signs-definitive-agreement-to-acquire-fin/ ；Dealroom 对价/ARR 分析（2026-06-16）— https://dealroom.co/charts/fin-intercom ；Chargebee 对 Fin FP&A 的访谈（2026-05-18）— https://www.chargebee.com/blog/how-fin-is-rebuilding-fpa-for-outcome-based-ai/ （后两者为第三方/公司自述；Fin 毛利为受访自述）
22. Anthropic PBC, Form S-1/A（2026-11-10）— https://www.sec.gov/Archives/edgar/data/2130357/000162828026072484/anthropicpbc-sx1ax2.htm ；Renaissance Capital 财务摘要（2026-11-02）— https://www.renaissancecapital.com/IPO-Center/News/122533/anthropic-discloses-third-quarter-financial-results-ahead-of-multibillion
23. Safeguard, “OpenAI gross margin and inference spend: what has been reported”（2026-10-19，转引 The Information 等私密文件）— https://safeguard.sh/resources/blog/openai-gross-margin-and-inference-spend-what-has-been-reported
24. Harvard Business School 交易数据研究（经 TMC Insight 报道，2026-12-07；NBER w35953）— https://insight.tmcnet.com/insight/harvard-business-school-finds-paid-ai-adoption-stuck-at-2-9-mxcu0gno
25. RevenueCat, “State of Subscription Apps 2026”（2026；含 AI 退款 4.2% vs 非 AI 3.5%、峰值 16%）— https://www.revenuecat.com/state-of-subscription-apps （摘要取自 PDF 页面搜索）
26. Apple Developer, “Adjustments to the China storefront of the App Store on iOS and iPadOS”（2026-03-12）— https://developer.apple.com/news?id=dadukodv ；微信支付商户费率文档（2026-12-27 更新）— https://pay.weixin.qq.com/doc/v3/merchant/4012076387.md
27. Runwise, 《Agent 商业化的 4 种定价方式》（2026-09-26）— https://runwise.co/corporate-innovation/genai/273352/ （第三方分析，含 Salesforce 四种计价与 Fin 访谈要点）
28. 内部前置报告：`deep-00-synthesis.md`、`deep-05-cost-unit-economics.md`、`deep-08-trust-compliance.md`（2026-12-27）
29. Apple/微信之外的中国安卓渠道抽成：本轮未取得统一官方费率，**未能核实**
30. Locus Pro, “Outcome-based pricing for AI: examples and margin math”（2026-11-10）— https://paywithlocus.com/guides/outcome-based-pricing
31. Business Model Analyst 对 Sierra 的定价分析（2026-11-24，含“银行场景约 $1/解决对话”的第三方估算）— https://businessmodelanalyst.com/fr/sierra-30-milliards-de-dollars-tarification-des-resultats-par-rapport-a-la-finance/ （**弱，不可当官方价**）
32. OpenAI, ChatGPT 套餐与价格（2026-05-11 页面；Go $8、Plus $20、Pro 起 $100、Pro 最高 $500 API 额度）— https://chatgpt.com/zh-Hans-CN/pricing/
33. Opslyft, “Total Cost of AI (TCA): How to Calculate It in Two Steps”（2026-11-23；对 FinOps TCA 成本池/产品专属成本的整理）— https://www.opslyft.com/blog/total-cost-of-ai
