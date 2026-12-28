# R0 最终四臂评测（2026-12-28）

这是 R0 的 40+8 任务四臂 K=8 正式运行结果。原始运行目录（未入 git）：
`eval/runs/deepseek-pilot/final-k8-2026-12-28/`。

## 运行配置

- 套件：`eval/suites/r0-main.json`（`r0-main` / `r0-2026-12-28`，40 主任务 + 8 边界任务，共 48 个）
- K：8；四臂：A 无记忆、B 经验、C 等预算最多 4 次新会话、D 选择性注入
- 模型：`deepseek/deepseek-v4.1-flash-1214`
- 网关 provider 路由：`shengsuanyun`
- 上游：`https://router.shengsuanyun.com/api/v1`（实际响应里的 provider 为 `Other-D-1`；价格表按胜算云模型页的 DeepSeek 峰谷价口径）
- 价格表：`shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28`（含北京时间工作日峰时 09:00–12:00、14:00–18:00；谷时为基础价）
- 统一任务预算 B：`9200 micros`（CNY 0.0092），来自 20 个开发任务 A 臂的全局 P90 6133 × 1.5；四臂相同
- 经验库：`sujinn-r0-frozen-deepseek-v4.1-flash-1214`，版本 `frozen-2026-12-28`；5 张卡，均通过严格门禁，`allow_unverified=false`
- 实际运行时间：2026-12-28 14:09:46–20:40:28 CST（约 6 小时 31 分）
- 计划/实际运行：1536 / 1536

## 总体结果

1536 次运行中 1415 次通过独立验收（原始验收率 92.1%），121 次失败；另有
430 个验收通过的 run 成本超过 B，不计入 success@B。因此 success@B 总数是
985/1536（64.1%，仅作汇总参考，主指标按臂报告）。

| 臂 | success@B (95% CI) | 验收通过/384 | 验收通过但超B | CPS@B (micros) | 总成本 (micros) |
| --- | --- | ---: | ---: | ---: | ---: |
| A 无记忆 | 0.659 [0.542, 0.768] | 351 | 98 | 14,765.6 | 3,735,694 |
| B 经验 | 0.609 [0.495, 0.724] | 359 | 125 | 17,583.3 | 4,114,482 |
| C 等预算重试 | 0.664 [0.549, 0.773] | 351 | 96 | 13,917.4 | 3,548,948 |
| D 选择性注入 | 0.633 [0.516, 0.745] | 354 | 111 | 15,631.4 | 3,798,434 |

原始验收率：A 91.4%、B 93.5%、C 91.4%、D 92.2%。B 的原始验收率最高，但总成本也
最高；在固定预算下 B 的 success@B 反而最低。C 共 384 个 run 发起了 409 次 worker
会话（12 个 run 重试，共 25 次额外会话）；报告中的 `retry_rate=0.5208` 是“每任务
额外 worker 会话数”（25/48），不是 per-run 重试率（per-run 为 6.5%）。

总成本 15,197,558 micros（约 ¥15.20）。成本分项仅含模型 token：input_uncached
3,361,891、cache_read 1,339,091、output 6,977,812、reasoning 3,518,764 micros；
cache_write/tool/other 均为 0。工具、记忆构建/维护、人工、设备/电量尚未摊入。

## 主集与边界集

success@B：

| 集合 | A | B | C | D |
| --- | ---: | ---: | ---: | ---: |
| 主集 40 任务（每臂 320 次） | 62.5% | 56.9% | 62.5% | 59.1% |
| 边界 8 任务（每臂 64 次） | 82.8% | 81.3% | 85.9% | 84.4% |

主集上 B/D 低于 A；边界任务上四臂都高于主集，C 最高。

## 按任务族的 success@B（每格 = 该族每臂 64 次中的成功数）

| 任务族 | A | B | C | D |
| --- | ---: | ---: | ---: | ---: |
| file_convert | 49 | 44 | 47 | 49 |
| spreadsheet_cleanup | 58 | 49 | 54 | 48 |
| receipt_archive | 9 | 4 | 12 | 6 |
| research_draft | 30 | 29 | 37 | 37 |
| scheduled_followup | 54 | 56 | 50 | 49 |
| boundary | 53 | 52 | 55 | 54 |

任务族层面每臂只有 64 个 run，以下是探索性信号，不足以做族级统计结论：
B 在 scheduled_followup 略好，但在 file_convert / spreadsheet_cleanup /
receipt_archive 更差；D 在 research_draft 明显好于 A/B，但在 spreadsheet_cleanup /
receipt_archive 更差。receipt_archive 全臂都弱。

## 臂间配对比较（主指标 success@B，左臂 − 右臂）

| 比较 | 差值 | 95% CI | 置换 p 值 |
| --- | ---: | --- | ---: |
| A − B | +4.95pp | [−1.30, +10.68] | 0.1337 |
| A − C | −0.52pp | [−4.69, +3.91] | 0.9069 |
| A − D | +2.60pp | [−2.60, +8.07] | 0.4113 |
| B − C | −5.47pp | [−10.16, 0.00] | 0.0462 |
| B − D | −2.34pp | [−7.03, +3.13] | 0.4693 |
| C − D | +3.13pp | [−1.56, +7.81] | 0.2429 |

只有 B−C 的名义 p<0.05（C 高于 B 约 5.5pp），但 95% CI 上界为 0，且未做多重比较
校正，只能当作弱信号。没有看到记忆臂相对 A 的统计显著收益。

预算曲线（success@B）：

| 臂 | 0.5B | 0.75B | B | 1.25B |
| --- | ---: | ---: | ---: | ---: |
| A | 22.1% | 50.8% | 65.9% | 78.6% |
| B | 21.6% | 40.9% | 60.9% | 75.5% |
| C | 23.2% | 49.5% | 66.4% | 77.6% |
| D | 22.9% | 40.6% | 63.3% | 77.9% |

到 1.25B 时 B/D 仍未反超 A。C 在 B 附近最高，1.25B 时略低于 A。

## 主要结论

1. 在本轮统一预算口径下，**没有证据表明当前经验库（B）或选择性注入（D）提高了
   success@B 或降低了每成功成本**；A 仍然是最稳的参照。C 的 success@B 略高、CPS@B
   最低，但相对 A 的差异在噪声内（A−C 仅 −0.5pp，p=0.91）。
2. B 的原始验收率高于 A（93.5% vs 91.4%），但额外记忆上下文使总成本上升
   （4.11M vs 3.74M micros），在固定预算下抵消了质量收益。B/D 的劣势主要是成本，
   不是验收率。
3. B 和 D 的固定价敏感性（见下）说明，峰时价格可能把记忆的质量收益压掉了。当前
   结果不能推出“记忆无用”，只能推出“当前经验卡 + 当前价格/预算口径下未回本”。
4. 数据质量需要处理：`rs02-compare-runtime` 与 `bd04-far-image-ocr` 两个任务四臂
   原始验收均为 0/32；`bd04` 还产生多次 300 秒超时。r01、r03 主要是验收通过但
   超预算；r04、r08 验收通过率也低。receipt_archive 全臂 success@B 只有
   9/4/12/6。这些任务在下一轮前应逐个复核，而不是继续加样本。

## 固定谷时价格敏感性（非预注册，不进入主结论）

将每个 run 的 token 分项按价格表的**谷时基础价**重新计算（忽略运行实际时刻，
run 级向上取整），仍用 B=9200：

- A/B/C/D 的 success@B 分别为 88.5%、88.5%、88.5%、89.1%（均为 340/384，D 为
  342/384）。
- 在 1.25B 下为 A 89.6%、B 92.4%、C 89.1%、D 91.7%。

这支持一个假设：本轮 B/D 在固定预算下的失败主要由峰时价格造成的超预算引起，
记忆可能提高验收质量。但这是事后分析，不改变已预注册的主结果；下一轮应在
**固定价格/固定时段**（或先把预算按同一峰谷口径校准）后再做一次正式比较。

## 限制与已知问题

- **预算与价格时段不一致**：B=9200 由谷时开发 A 臂的 P90×1.5 校准，但正式运行
  14:09–20:40 跨越了峰时；430 个 run 验收通过但超 B。最终 success@B 对运行时点
  敏感，这是本轮最大的方法学问题。
- **价格假设**：上游响应 provider 为 `Other-D-1`，并非页面上命名的 DeepSeek；
  价格表使用模型页公布的 DeepSeek 峰谷价。测试密钥账户余额变化与本地估算量级
  一致，但没有拿到官方逐笔账单。每个 attempt 的成本按 attempt 结束时刻取价，
  跨峰谷边界的 attempt 会有小时点误差。
- **任务问题**：如上；`rs02` 和 `bd04` 原始验收 0/32，r04/r08 原始验收也低。
  `bd04` 单次最高约 300 秒，最终 8 次 worker 超时（错误类
  `dsh_error: worker run timed out`）。
- **经验库**：5 张卡是手工写的 Task Playbook，随后用 20 个开发任务验证并冻结，
  不是从成功轨迹自动抽取；`harm_rate=0.0` 只表示受限固定工具 harness 中未观察到
  有害动作，不是独立 harm audit。每张卡仅 4 次 verified success。
- **成本范围**：只计模型 token。工具、记忆构建/维护、人工、设备电量未计入。
  开发阶段 A 臂 20 次成本 76,569 micros、B 臂 20 次 88,024 micros，均未摊入
  本报告的 CPS@B。
- **重试口径**：C 的 `retry_rate` 字段是额外 worker 会话/任务（0.5208）；per-run
  重试率为 25/384≈6.5%。C 的 budget_exhausted_rate 也最高（8.6%）。
- **预演数据**：正式运行前对测试任务 `sc02-customer-totals` 做过一次 K=1 四臂
  接入冒烟（未计入 1536 次正式 run，也未用于修改预算或经验卡）。

## 建议的下一步

1. 下一轮先固定价格场景（全谷时/固定价，或按同一峰谷模型校准预算），再预注册
   一次正式对照；否则 success@B 会被运行时点混杂。
2. 在下一轮前复核 `rs02-compare-runtime`、`bd04-far-image-ocr` 等零验收任务，
   以及 receipt_archive 的任务/验收脚本；测试集修改后不能再用本轮数据当同一基线。
3. 经验库改为从成功轨迹抽取并在独立 dev 集验证；逐族检查经验卡是否造成
   file/spreadsheet/receipt 退化，并加入独立 harm 审核。
4. 补齐工具、记忆构建/维护、人工、设备成本口径后，再谈 CPS 回本点。
5. 当前经验库建议只保留为候选/研究资产，不进入产品默认记忆。

## 复现

未入 git 的原始文件在 `eval/runs/deepseek-pilot/final-k8-2026-12-28/`：
`runs.jsonl`、`report.json`、`meta.json`、`gateway.db`、`eval.stderr.log`。

本目录的 `runs.jsonl.gz` 是原始 runs.jsonl 的 gzip，`report.json` 与 `meta.json` 与
原始文件一致。SHA-256：

- report.json `710250cb791e06b709a1b03397e38ed964f1ba8747819524d98db4d4386c6dc1`
- meta.json `c367ae3452542648732c3b5222bf7acc9dcf2a90bb84494a1545870c2cc4dbad`
- runs.jsonl.gz `6364ce283dda1d5fdd7ef76c062daa791edc56f7f508c8f3f03e17fb4374a72f`
- 原始 runs.jsonl `686777e4c2455ecd784d24fcfc02dfdf7d2c9840152d701a7c1e2a24df405d4c`

最终运行命令（密钥由环境变量提供，不写入仓库）：

```bash
./target/debug/sujinn-eval run eval/suites/r0-main.json \
  --out eval/runs/deepseek-pilot/final-k8-2026-12-28 \
  --gateway-url http://127.0.0.1:8788 \
  --price-file eval/prices/shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28.json \
  --provider shengsuanyun \
  --model deepseek/deepseek-v4.1-flash-1214 \
  --experience eval/experience/r0-frozen-deepseek-v4.1-flash-1214-2026-12-28.json \
  --timeout-seconds 300
```
