# R1-B2 阶段门禁：固定工具任务闭环 + 任务令牌预算 + App 任务面板

- 日期：2026-12-31（Asia/Shanghai）
- 状态：**宿主端 PASS；真机端待 ADB 重连后验证**
- 目标：把 R1 从“能聊天”推进到“Worker 只能用固定工具完成一个文件任务”，
  并为每次 Worker 尝试签发真实的网关任务令牌；App 提供最小任务面板。

## 范围

1. **Worker 固定工具**
   - `sujinnd` 默认对 DSH 启用 `with_fixed_tools()`，禁用原生 Bash/文件/Web 等
     工具。
   - Worker 启动时挂载 `sujinn-tools-mcp`，root 指向任务工作区；Lead 仍挂
     `sujinn-mcp`（编排工具）。
   - rootfs 现在包含 `/opt/sujinn/bin/sujinn-tools-mcp`。
2. **真实任务令牌与预算**
   - engine 在设置 `SUJINN_GATEWAY_ADMIN_TOKEN` / `SUJINN_GATEWAY_BASE_URL` 后
     启动本地 token broker。
   - 启动时为 Lead 签发一个短期任务令牌；每次 Worker 尝试按任务剩余预算签发
     一个短期令牌，注入 `SUJINN_GATEWAY_KEY`，结束后读取
     `/v1/task-tokens/current` 并写入 `attempts.tokens`，再撤销旧令牌。
   - 网关以 `--require-task-tokens` 运行；未登记/撤销/过期令牌被拒绝，超预算
     返回 402 `budget_exhausted`。
   - 任务预算优先取设置 `budget.task_tokens`，否则取
     `SUJINN_TASK_BUDGET_TOKENS`（rootfs wrapper 默认 40305）。
   - 预算耗尽时暂停任务；Worker 失败时若任务已被暂停/取消，子任务和 attempt
     会收尾为 interrupted（修复了之前可能卡在 running 的问题）。
3. **App 任务面板**
   - App `0.5.0` 新增 `EngineClient`（OkHttp WebSocket + JSON-RPC）和任务面板：
     创建 Bot/任务、轮询状态、验收、读取 `done.txt` 交付物。
   - App 读取 engine 运行元数据中的端口和运行时 token（只在内存中使用，不写
     日志），沿用现有本机 loopback RPC。

**开发期边界**：

- rootfs wrapper `start-sujinnd.sh` 仍启动本地 mock 网关（无 upstream）并写入
  一个 dummy key 文件；网关 mock 工具只在请求 tools 列表包含
  `mcp__sujinn-tools__file_write` 时返回工具调用（`--mock-tool-requires-offer`），
  以便 Lead 和 Worker 共用同一网关而不互相误触。
- 这不是生产模型网关/账号鉴权；产品需要云端网关、App token proxy、
  Keystore 和真实预算/计费。
- App 任务面板是 R1 最小验证界面，不含完整对话/审批/交付体验。

## 通过标准

### 宿主验证（已完成）

1. 网关 `--require-task-tokens` 下，Lead 使用引擎签发的任务令牌完成聊天。
2. 创建 Bot 和简单文件任务；Worker 通过 `mcp__sujinn-tools__file_write`
   写入 `done.txt`。
3. 任务从 `active` → 子任务 `awaiting_review` → `subtasks.accept` → `done`。
4. `done.txt` 内容为 `done by sujinn fixed tool`。
5. 引擎日志出现 `minted worker task token`、`settled worker task token`，并
   将实际 token 写入 `attempts.tokens`（本次示例 5689）。
6. 预算耗尽（`SUJINN_TASK_BUDGET_TOKENS=1`）时网关返回 402，任务变为
   `paused`、子任务 `interrupted`，不卡在 `running`。

### 真机验证（待 ADB 重连）

1. 安装 App `0.5.0`，推送最新 rootfs 并启动 engine；`/api/health` 与
   `/api/ready` 通过。
2. 在 App 任务面板点击“运行示例任务”，出现任务/子任务状态；最终停在
   awaiting_review。
3. 点击“验收交付”，任务变为 done，面板显示 `done.txt` 内容。
4. 真机日志出现 worker token 签发/结算，无真实模型费用。
5. 重复运行 engine 门禁时回归通过。

## 当前证据（宿主）

- Rust：`cargo test --workspace --quiet` 通过（17 + 15 + 49 + 12 等，全部
  passed，0 failed）。
- Worker 任务（require_task_tokens=true）：
  ```text
  minted worker task token task=<id> budget_tokens=40305
  settled worker task token spent_tokens=5689 remaining_tokens=34616 valid=true
  after-worker {"task":"active","subtask":"awaiting_review","result":"sujinn dev gateway mock reply"}
  subtask accepted
  final {"task":"done","subtask":"done"}
  file done by sujinn fixed tool
  ```
- 预算耗尽测试：
  ```text
  tasks [('...', 'paused')]
  subtasks [('...', 'interrupted')]
  attempts [('interrupted', 2796, ...)]
  ```
- App：`0.5.0`（versionCode 8）构建成功；新增 OkHttp 依赖与任务面板。
- 最新 rootfs：约 266MB tar，包含 `sujinnd.real`、固定工具 MCP 和启用
  `require-task-tokens` 的开发包装脚本；宿主任务门禁脚本已实际跑通。

## 复现（宿主）

```bash
SUJINN_GATEWAY_ADMIN_TOKEN=test-admin \
  target/release/sujinn-gateway --listen 127.0.0.1:8788 --model sujinn-dev \
  --usage-db /tmp/gateway.db --require-task-tokens \
  --mock-tool-name mcp__sujinn-tools__file_write \
  --mock-tool-args '{"path":"done.txt","content":"done by sujinn fixed tool"}' \
  --mock-tool-requires-offer

# engine 环境：SUJINN_GATEWAY_ADMIN_TOKEN、SUJINN_GATEWAY_BASE_URL、
# SUJINN_TOOLS_MCP_BIN、SUJINN_TASK_BUDGET_TOKENS 等

# 真机门禁（App 已启动 engine、已推送最新 rootfs）
runtime/rootfs/verify-worker-task.sh
```

## 下一阶段

1. 真机验证本门禁，并记录 App 任务面板截图/日志。
2. 把 App 的 engine RPC 从明文 loopback WebSocket 推进到 per-launch token、
   鉴权与任务 UI 审批；补 FGS/Keystore/SAF。
3. 把 dump 的 rootfs mock 网关替换为云端模型网关和 App token proxy。
4. 将 `sujinn-tools-mcp` 的文档/OCR 工具也纳入任务验收，补固定工具负向测试
   （模型尝试原生 Bash/Web 必须失败）。
