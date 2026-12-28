# sujinn R0 评测集

- `suites/r0-main.json`：40 个主任务（文件转换、表格整理、票据归档、资料调研、定时摘要/跟进各 8 个）+ 8 个边界任务；K=8、四臂，共 1536 次计划运行。
- `fixtures/<task-id>/`：合成夹具，不含真实客户数据。
- `suites/dev-20.json`：20 个开发/调参任务（5 族各 4 个，K=1）；与 40+8 测试集实例隔离，不能进入最终测试报告。
- `dev_fixtures/<task-id>/`：开发任务夹具。
- `acceptance/`：独立 Python 验收器；输入 JSON，输出 `{accepted, success_basis, failure_class, checks}`。
- `build_r0.py`：重建夹具和 `r0-main.json` 的生成脚本。
- `build_dev.py`：重建开发夹具和 `dev-20.json` 的生成脚本。

预算已用 20 个开发任务的真实 A 臂运行校准：全局统一
`B = nearest-rank P90 × 1.5 = 9200 micros (CNY 0.0092)`，写入 `dev-20.json`
和 `r0-main.json` 的全部任务（含边界任务），四臂共用同一 B。证据见
`calibrations/2026-12-28-deepseek-v4.1-flash-1214.json`。旧的任务族临时预算
已作废。正式实验仍需冻结模型、价格表、工具和 harness 版本。

本地自检（不调用模型）：

```bash
python3 eval/build_r0.py
python3 eval/test_acceptance.py
cargo run -p sujinn-eval -- validate eval/suites/r0-main.json
```

开发任务自检：

```bash
python3 eval/build_dev.py
python3 eval/test_acceptance.py eval/suites/dev-20.json eval/dev_fixtures
cargo run -p sujinn-eval -- validate eval/suites/dev-20.json
```

用开发任务调 B 的示例（需要候选经验库和真实模型/价格表）：

```bash
./target/debug/sujinn-eval run eval/suites/dev-20.json \
  --out eval/dev-runs/<candidate> \
  --fixture-root eval/dev_fixtures \
  --gateway-url http://127.0.0.1:8787 \
  --price-file eval/prices/<frozen>.json \
  --experience eval/experience/<candidate>.json \
  --allow-unverified-experience \
  --arm B --provider sujinn-gateway --model sujinn-dev
```

候选经验库未达到上线门禁时用 `--allow-unverified-experience` 调参；正式冻结库应去掉该开关，先通过 `validate-experience`。调完 B 后冻结经验库，再对 `r0-main.json` 做最终四臂评估。不要用 `dev-20` 的结果作为最终测试集结论。

经验库门禁检查：

```bash
cargo run -p sujinn-eval -- validate-experience eval/experience/<frozen-bank>.json
```

### 真实模型校准与经验库冻结（2026-12-28）

已使用真实模型 `deepseek/deepseek-v4.1-flash-1214`（胜算云
`https://router.shengsuanyun.com/api/v1`）跑通本地网关、DSH、固定工具和独立
验收。API key 只从环境变量读取，不进入仓库。

```bash
export SUJINN_GATEWAY_UPSTREAM_KEY="$(cat /root/.config/sujinn/eval-upstream.key)"
./target/debug/sujinn-gateway \
  --listen 127.0.0.1:8788 \
  --model deepseek/deepseek-v4.1-flash-1214 \
  --upstream-url https://router.shengsuanyun.com/api/v1 \
  --usage-db eval/runs/<run>/gateway.db

./target/debug/sujinn-eval run eval/suites/dev-20.json \
  --out eval/runs/deepseek-pilot/dev-A-calibration \
  --fixture-root eval/dev_fixtures \
  --gateway-url http://127.0.0.1:8788 \
  --price-file eval/prices/shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28.json \
  --provider shengsuanyun --model deepseek/deepseek-v4.1-flash-1214 \
  --arm A --k 1

python3 eval/calibrate_budgets.py \
  --dev-suite eval/suites/dev-20.json \
  --dev-runs eval/runs/deepseek-pilot/dev-A-calibration/runs.jsonl \
  --report eval/calibrations/2026-12-28-deepseek-v4.1-flash-1214.json \
  --apply-to eval/suites/dev-20.json --apply-to eval/suites/r0-main.json

./target/debug/sujinn-eval run eval/suites/dev-20.json \
  --out eval/runs/deepseek-pilot/dev-B-verification-unified \
  --fixture-root eval/dev_fixtures \
  --gateway-url http://127.0.0.1:8788 \
  --price-file eval/prices/shengsuanyun-deepseek-v4.1-flash-1214-2026-12-28.json \
  --provider shengsuanyun --model deepseek/deepseek-v4.1-flash-1214 \
  --experience eval/experience/dev-seed-candidate.json \
  --allow-unverified-experience --arm B --k 1

python3 eval/freeze_experience.py \
  --candidate eval/experience/dev-seed-candidate.json \
  --dev-suite eval/suites/dev-20.json \
  --dev-runs eval/runs/deepseek-pilot/dev-B-verification-unified/runs.jsonl \
  --out eval/experience/r0-frozen-deepseek-v4.1-flash-1214-2026-12-28.json \
  --report eval/calibrations/experience-freeze-2026-12-28-deepseek-v4.1-flash-1214.json \
  --name sujinn-r0-frozen-deepseek-v4.1-flash-1214 --version frozen-2026-12-28
```

当前真实运行摘要：

- 开发任务 A 臂：20/20 accepted，总成本 76,569 micros，平均墙钟 11.0 秒；
  全局 P90 = 6,133 micros，因此 B = 9,200 micros。
- 开发任务 B 臂（候选经验库）：20/20 accepted 且都在 B 内，总成本 88,024
  micros；5 个任务族各 4 个 verified success，冻结经验库通过严格门禁。
- 四臂冒烟（`dev-sp02-totals`）：A/B/C/D 均 accepted，C 在成功时只跑 1 次会话。
- **40+8 正式 K=8 四臂评测尚未运行**；上述开发运行不能作为最终测试集结论。

冻结经验库是 `experience/r0-frozen-deepseek-v4.1-flash-1214-2026-12-28.json`；
候选库 `experience/dev-seed-candidate.json` 只剩审计/复现用途。冻结报告明确
记录：`harm_rate=0.0` 只表示在受限固定工具 harness 中未观察到有害动作，不是
独立的 harm audit；经验卡是预置 Task Playbook 后经 B 臂验证，不是自动从轨迹
抽取。

执行一次评测（把任务→臂→重复串起来，DSH 通过开发网关调用模型）：

```bash
cargo build -p sujinn-eval -p sujinn-gateway -p sujinn-mcp

# 先启动开发网关（生产 R0 请换成真实模型/真实价格表）
./target/debug/sujinn-gateway \
  --listen 127.0.0.1:8787 --usage-db /tmp/sujinn-gateway.db

# 完整矩阵（必须提供真实价格表和冻结经验库；dev-zero 只能用于流程联调）
./target/debug/sujinn-eval run eval/suites/r0-main.json \
  --out eval/runs/2026-12-28 \
  --gateway-url http://127.0.0.1:8787 \
  --price-file eval/prices/<frozen>.json \
  --experience eval/experience/<frozen-bank>.json \
  --provider sujinn-gateway --model sujinn-dev
```

smoke 子集示例：

```bash
./target/debug/sujinn-eval run eval/suites/r0-main.json \
  --out /tmp/sujinn-smoke \
  --gateway-url http://127.0.0.1:8787 \
  --price-file eval/prices/dev-zero.json \
  --task fc01-merge-pdfs --arm A --k 1
```

需要 B/D 臂时追加：

```bash
  --experience eval/experience/smoke-synthetic.json \
  --allow-unverified-experience
```

`runs.jsonl` 每次 run 追加写入并 flush；`report.json` 由 `sujinn-eval report` 同一套统计生成；`meta.json` 记录模型、网关、价格表、夹具/验收目录、经验库和完成状态。`run` 默认单并发、顺序执行，`--task/--arm/--k` 只用于 smoke 或调试，R0 正式报告不得使用过滤后的结果。

### 四臂实现

- **A**：不注入经验，1 次 worker 会话。
- **B**：冻结经验库中同任务族的 top-2 卡片注入任务提示开头；`--experience` 未提供时 `run` 会直接拒绝包含 B/D 的运行。
- **C**：无经验；最多 4 次新会话，复用同一任务工作区和同一任务预算；成功即停，累计成本达到预算后不再开新会话。每次尝试有独立的 `SUJINN_TASK_TOKEN`，成本按各次网关用量求和。
- **D**：同任务族且任务提示命中卡片触发词时才注入；当前是单轮 Worker 下的相关性门控近似，不是多轮/阶段切换门控。

每次 run 的 `attempts` 记录实际 worker 会话数；报告给出 `worker_attempts` 和 `retry_rate`。经验库格式见 `eval/experience/smoke-synthetic.json`。该文件是**仅用于管道测试的合成卡**。真实开发运行已构建并冻结 `experience/r0-frozen-deepseek-v4.1-flash-1214-2026-12-28.json`：真实模型 B 臂 20/20 accepted 且都在统一预算内，5 张卡各至少 4 次 verified success；运行证据见 `calibrations/experience-freeze-2026-12-28-deepseek-v4.1-flash-1214.json`。经验集与测试集实例隔离。

默认情况下，`run` 会调用 `ExperienceBank::validate_for_experiment()`：启用的卡片必须有至少 2 次已验证成功、`harm_rate < 0.05`、来源任务和非空最近验证时间；不满足时在开始运行前拒绝。`--allow-unverified-experience` 只用于 smoke 或候选库调参，不能用于正式 R0 报告。`meta.json` 会记录该开关。

报告包含：每臂 `success@B` / `CPS@B` 的任务级 bootstrap 95% CI、`0.5B/0.75B/B/1.25B` 预算曲线、`pass^K`、成本分位、模型成本分项合计（input_uncached/cache_read/cache_write/output/reasoning/tool/other，单位 micros）、缓存命中率、失败分类，以及臂间任务级配对 bootstrap CI 和符号翻转置换 p 值。Bootstrap 默认 10,000 次、固定 seed（见 `BOOTSTRAP_REPETITIONS` / `BOOTSTRAP_SEED`），同一输入报告可复现；不把零成功任务的 CPS 当成 0 或无穷大平均掉。成本分项目前只覆盖计费模型调用，不包含工具、记忆构建、人工或设备成本。

任务集需要与经验集/测试实例隔离；当前所有夹具都是测试用合成数据。真实价格表、统一预算、开发任务 A/B 运行和冻结经验库已就绪；仍缺 40+8 正式 K=8 四臂运行与最终报告。正式报告前仍需确认价格表与供应商账单对账、run 顺序/harness，以及（如适用）独立 harm 审计。
