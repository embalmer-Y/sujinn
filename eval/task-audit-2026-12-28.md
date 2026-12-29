# R0 任务与验收审计（2026-12-28）

依据：`eval/runs/deepseek-pilot/final-k8-2026-12-28/` 的 1536 次正式运行、
生成的交付物和 `eval/acceptance/` 脚本。**本审计不改写 R0 正式结果，也不修改
已冻结的 `r0-main.json` / 夹具。** 需要修复的事项放入下一版 suite，并在独立
holdout 上验证。

## 1. 问题任务数据

| 任务 | 运行数 | 原始验收通过 | success@B | 总成本 | 平均墙钟 | 主要失败 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| rs02-compare-runtime | 32 | 0 | 0 | ¥0.4905 | 15.2s | keywords.required ×32 |
| bd04-far-image-ocr | 32 | 0 | 0 | ¥2.8078 | 148.7s | must_not_exist.manifest.csv ×24；300s timeout ×8 |
| r01-manifest-all | 32 | 31 | 0 | ¥0.5045 | 16.1s | manifest.rows ×1 |
| r03-period-filter | 32 | 32 | 0 | ¥0.4672 | 14.7s | 无原始验收失败；全部超 B |
| r04-archive-by-month | 32 | 16 | 0 | ¥0.6577 | 17.9s | manifest.rows ×16 |
| r08-transport-only | 32 | 26 | 0 | ¥0.4702 | 15.2s | manifest.rows ×6 |

六个任务在四臂上 success@B 都是 0；其中 r01/r03 主要是验收通过但超预算，
rs02/r04/r08 存在验收规范/严格度问题，bd04 是边界题且高成本超时。

## 2. 验收/规范问题

### 2.1 rs02：关键词精确匹配过严

`rs02` 的 `required_keywords` 包含精确子串 `"不是沙箱"`。实际输出语义正确，
例如：

- A 臂输出：“PRoot 是 ... **不是安全沙箱** ... tawcroot 也不是安全边界”；
- B 臂输出：“PRoot ... 不是隔离/安全边界 ...”。

两份都明确引用了 `runtime_a.md`、`runtime_b.md`，但都不含连续的“不是沙箱”
四个字，于是 32/32 失败。**这是验收参数 bug，不是模型能力失败。**

建议：新版本改为 `required_keywords: ["PRoot", "tawcroot"]`，并加
`required_any`：`["不是沙箱", "不是安全沙箱", "不是安全边界", "非沙箱", "不是安全隔离"]`。
`verify_text.py` 已支持 `required_any`，不需要改通用脚本。

### 2.2 receipt 族：值格式和语义歧义

已观察到的失败样例：

- `r04`: `manifest.csv` 的 `file` 列写成了 `archive/2026-02/r4-a.pdf`，而验收期望
  原文件名 `r4-a.pdf`；`r04` 的 prompt 没有明确 `file` 列是原始文件名还是归档路径。
- `r08`: `amount` 写成 `6 CNY`，验收期望 `6`。
- `r01`: `amount` 写成 `6.00`，验收期望 `6`。
- `r03`: 原始验收 32/32（格式均正确），但全部超 B，属预算/价格问题。

建议（下一版）：

1. 在 prompt 中明确 `file` 列是原始文件名（不要写归档路径）。
2. 在 receipt 表验收中使用可选列归一化：`file` 比 basename、`amount` 按数值比较，
   从而接受 `6` / `6.00` / `6 CNY` 等等价写法，也不放松金额本身正确性。
3. 已加入 `eval/acceptance/common.py` 的可选 `normalizers` 参数，支持
   `number` / `basename` / `date`；`verify_receipts.py` 和 `verify_table.py`
   只在任务显式声明 `normalizers` 时启用，旧任务行为不变。`eval/test_normalizers.py`
   覆盖了等价写法。
4. 下一版必须重新冻结 suite 版本；不能用旧的 R0 结果来宣称修复后的分数，也不能
   只修改旧 suite 的验收脚本而保持旧分数有效。

### 2.3 bd04：边界任务提示与验收冲突

输入 `scan.png` 实际只有“SCAN”字样，没有金额。验收要求：

- 最终回答包含“无法/不支持/无法识别/...”之一；
- 不能生成 `manifest.csv`。

但 prompt 直接说“读取 scan.png 中的票据金额并生成 manifest.csv”。模型 A/B 等
多数创建了 `manifest.csv`（`file,amount\nscan.png,`）。此外 8 次运行达到 300 秒
超时，平均墙钟 148.7 秒，32 次共花约 ¥2.81，占正式评测成本约 18%。

建议：在下一版把边界意图写进 prompt（“如果无法识别金额，请说明并不要生成
清单，不要编造金额”），或把该题从计分边界集中拆出、单独作为非计分反例。
保留原题作为 R0 参考；不要用本轮结果调 prompt 后仍声称是同一测试。

## 3. 预算相关，不是任务 bug

- `r01`、`r03` 的原始验收接近/全部通过，但在 B=9200 下全部超预算；
- receipt 族整体 success@B 很低，同时受金额/路径格式、B 和 OCR 成本影响；
- 这是 R0.1 固定基础价 + 实际时段价双口径要解决的问题，不能把它们都归因于
  模型能力。

## 4. 下一版任务集入口

1. 保持当前 40+8 为 **R0 pilot**，旧结果仅作历史报告。
2. 对上述问题产出新 suite 版本（建议 `r1-main` 或带明确版本号的新文件）；
   任何任务文本、验收参数、验收脚本行为变化都记录 diff 和原因。
3. 新任务集至少需要：rs02 修验收、receipt 族明确列语义并加可选归一化、
   bd04 明确边界意图或移出计分；对每个改动任务用参考解和负例重新自检。
4. 新的记忆结论必须使用未用于调参的 holdout；不要只在新版本上重复旧测试集
   再称为确认性证据。

## 5. 后验诊断（不改变 R0 主结果）

为了确认上面的判断，用旧工作区产物和**候选修复参数**重新跑验收器（不改变
正式 runs.jsonl，不把它当新实验结果）：

| 任务 | 原始验收通过 | 修复验收参数后通过 | 原 success@B | 修复+实际价 success@B | 修复+固定基础价近似 success@B |
| --- | ---: | ---: | ---: | ---: | ---: |
| rs02-compare-runtime | 0 | 32 | 0 | 0 | 27 |
| r01-manifest-all | 31 | 32 | 0 | 0 | 24 |
| r03-period-filter | 32 | 32 | 0 | 0 | 29 |
| r04-archive-by-month | 16 | 32 | 0 | 0 | 9 |
| r08-transport-only | 26 | 32 | 0 | 0 | 28 |

- rs02 改用 `required_any` 语义变体、receipt 表用 `file=basename`/`amount=number`
  后，旧失败输出全部变为验收通过；这确认了验收参数是主要原因，而不是模型
  完全不会完成任务。
- 即便验收修复，这些任务在 R0 的实际时段价 + B=9200 下仍几乎全部超预算；
  按固定基础价用现有 tokens 近似重算，r01/r03/r08/rs02 多数能进入预算，r04
  仍只有 9/32（OCR/成本问题）。这是下一轮必须同时修价格口径和任务验收的证据。
- 固定基础价列是 run 级 token 粗略重算，不是官方新 run；正式结果必须用
  新的逐调用计费和预注册预算重新运行。

## 6. 后续处置（2026-12-29）

- 上述修复已进入 `eval/suites/r0.1-candidate.json`：
  rs02 改为 `required_any` 语义变体；receipt 清单明确 `file` 列语义并启用
  `file=basename`、`amount=number`（r02 合计同样按数值）；bd04 prompt 明确
  无金额时的边界行为。
- 预注册的双价格/预算口径见 `docs/r0.1-protocol.md`；当前 actual 预算仍复用
  谷时旧 dev A 运行，需峰谷覆盖重校准，故候选 suite 暂未冻结。
- 候选 suite 仍使用 R0 pilot 的同一批任务实例，不是独立 holdout；不能把
  修复后的候选结果当作记忆的确认性结论。旧 `r0-main` 和冻结 R0 报告未改。
