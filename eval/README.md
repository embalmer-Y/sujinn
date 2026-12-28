# sujinn R0 评测集

- `suites/r0-main.json`：40 个主任务（文件转换、表格整理、票据归档、资料调研、定时摘要/跟进各 8 个）+ 8 个边界任务；K=8、四臂，共 1536 次计划运行。
- `fixtures/<task-id>/`：合成夹具，不含真实客户数据。
- `suites/dev-20.json`：20 个开发/调参任务（5 族各 4 个，K=1）；与 40+8 测试集实例隔离，不能进入最终测试报告。
- `dev_fixtures/<task-id>/`：开发任务夹具。
- `acceptance/`：独立 Python 验收器；输入 JSON，输出 `{accepted, success_basis, failure_class, checks}`。
- `build_r0.py`：重建夹具和 `r0-main.json` 的生成脚本。
- `build_dev.py`：重建开发夹具和 `dev-20.json` 的生成脚本。

预算在 `build_r0.py` 中按任务族暂定，尚未按真实模型价格和首轮运行校准；在正式实验前必须冻结预算、模型、价格表、工具和 harness 版本，并记录到报告里。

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

每次 run 的 `attempts` 记录实际 worker 会话数；报告给出 `worker_attempts` 和 `retry_rate`。经验库格式见 `eval/experience/smoke-synthetic.json`。该文件是**仅用于管道测试的合成卡**，不是开发任务构建的验证经验库；正式 R0 前必须用 `dev-20` 构建并冻结真实经验库，经验集与测试集实例隔离。当前 `dev-20` 的夹具和验收已完成，但经验抽取/构建仍需真实模型运行。

默认情况下，`run` 会调用 `ExperienceBank::validate_for_experiment()`：启用的卡片必须有至少 2 次已验证成功、`harm_rate < 0.05`、来源任务和非空最近验证时间；不满足时在开始运行前拒绝。`--allow-unverified-experience` 只用于 smoke 或候选库调参，不能用于正式 R0 报告。`meta.json` 会记录该开关。

报告包含：每臂 `success@B` / `CPS@B` 的任务级 bootstrap 95% CI、`0.5B/0.75B/B/1.25B` 预算曲线、`pass^K`、成本分位、模型成本分项合计（input_uncached/cache_read/cache_write/output/reasoning/tool/other，单位 micros）、缓存命中率、失败分类，以及臂间任务级配对 bootstrap CI 和符号翻转置换 p 值。Bootstrap 默认 10,000 次、固定 seed（见 `BOOTSTRAP_REPETITIONS` / `BOOTSTRAP_SEED`），同一输入报告可复现；不把零成功任务的 CPS 当成 0 或无穷大平均掉。成本分项目前只覆盖计费模型调用，不包含工具、记忆构建、人工或设备成本。

任务集需要与经验集/测试实例隔离；当前所有夹具都是测试用合成数据。正式预注册前还需要：真实模型/价格表/预算校准、由 `dev-20` 构建并冻结的真实经验库、以及 B/D 经验注入的对照验证。
