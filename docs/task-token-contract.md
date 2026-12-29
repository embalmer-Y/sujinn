# 本地任务令牌与 token 预算契约（R1 引擎级）

> 日期：2026-12-29。状态：开发网关和引擎领域组件已实现并用本地 mock 测试；
> Android App 的 Keystore/token proxy、云端账号鉴权和正式模型网关尚未实现。
> 2026-12-29 起任务预算统一为**总 token**；价格/成本只作独立账本诊断，不参与
> 任务 token 的预算判断。

## 1. 边界

- **长期厂商 API Key 只留在网关**（`SUJINN_GATEWAY_UPSTREAM_KEY`），不写入
  guest/app、不进入引擎事件、不出现在任务 token 或 API 响应。
- App/引擎按任务向 token proxy 申请**短期、可撤销、带模型 allowlist 和 token
  预算**的任务令牌；模型请求只用这个 Bearer token。
- 开发网关用本地管理密钥模拟“账号/订阅 token 签发”；生产必须换成用户鉴权、
  订阅校验、KMS、限流、审计和账单对账。
- 网关只存 token 的 SHA-256；原始 token 只在签发响应返回一次。

## 2. 本地网关 API

启动开发网关（启用任务令牌管理需要本地管理密钥；不再需要价格表）：

```bash
export SUJINN_GATEWAY_ADMIN_TOKEN='<local-admin-secret>'
export SUJINN_GATEWAY_UPSTREAM_KEY='<upstream-key>'   # 仅 upstream 模式需要
./target/debug/sujinn-gateway \
  --listen 127.0.0.1:8787 \
  --model deepseek/deepseek-v4.1-flash-1214 \
  --require-task-tokens
```

### 2.1 签发

`POST /v1/task-tokens`，头 `X-Sujinn-Admin: <SUJINN_GATEWAY_ADMIN_TOKEN>`：

```json
{
  "task_id": "t_...",
  "purpose": "task",
  "models": ["deepseek/deepseek-v4.1-flash-1214"],
  "budget_tokens": 40305,
  "ttl_seconds": 600
}
```

成功返回 201：`token`、`token_id`、`task_id`、`purpose`、`models`、
`budget_tokens`、`issued_at_ms`、`expires_at_ms`。`budget_tokens` 必须为
1..=1,000,000,000、TTL 为 1–86400 秒。模型列表是 allowlist；它不依赖本地
价格表。

`budget_tokens` 的口径是**累计 `total_tokens`**（prompt + completion 合计，
包含供应商报告的缓存读和推理 token），与 eval 的 `tokens.total` 预算同口径。

### 2.2 模型调用前的检查

`POST /v1/chat/completions` 使用任务令牌：

- 已登记 token：撤销或过期 → 401；模型不在 allowlist → 403
  `model_not_allowed`；累计有效用量 token 已达到预算 → 402
  `budget_exhausted`；
- 未登记 token：`--require-task-tokens` 时 → 401；否则仍按开发/eval 旧路径
  放行（**不强制 token 预算**，不能用于产品路径）；
- 预算检查发生在新调用之前。已经在途的一次调用在结束记账后可能让累计 token
  略超预算，下一次调用会被拒绝；这不是并发预留，也不是单次调用中途硬打断。

### 2.3 查询与撤销

- `GET /v1/task-tokens/current`，Bearer 任务令牌：返回 token 元数据、
  `spent_tokens`、`remaining_tokens`、`cache_hit_rate`、`expired`、`valid`。
  App/引擎据此决定是否再开新尝试或申请新 token。
  `cache_hit_rate = cache_read_tokens / prompt_tokens`（prompt 包含缓存读）。
- `DELETE /v1/task-tokens/{token_id}`，`X-Sujinn-Admin`：撤销旧 token。
- 每次模型调用仍写到 `/v1/usage` 和 `/v1/usage/calls`；上游响应 usage 缺失时
  不会伪造写入。价格/成本由 eval 或未来云端成本账本按 usage 与价格表另算，
  不从任务 token 预算里扣除。

旧的实验性价格预算 token 表会在打开数据库时改名为
`gateway_task_tokens_micros_legacy`，不再用于模型访问检查；新表从
`budget_tokens` 开始。

## 3. 多尝试（C 臂）轮换

引擎侧 `sujinn_engine::TaskBudget` 管任务级 token 账；每次 `begin_attempt()`
返回只包含**剩余 token 预算**的 `AttemptLease`。调用方协议：

1. 检查 lease 获得批准后，向 token proxy 申请新 token，`budget_tokens` 取
   `lease.budget_tokens`；
2. 撤销旧 token，避免旧令牌的剩余额度与新的额度叠加；
3. 尝试结束后从网关读取该 token 的累计 token，调用
   `settle_tokens(spent_tokens)`；
4. 再次 `begin_attempt()`；若已到 token 预算或尝试上限，返回 `BudgetStop`，
   不得再签发新 token 或启动尝试。

验收脚本/单测：

```bash
cargo test -p sujinn-gateway --quiet
cargo test -p sujinn-engine --quiet
```

`sujinn-gateway` 的测试覆盖：签发/token 预算耗尽 402/撤销/过期/模型不允许/
未登记 token 拒绝/管理接口不能被模型 token 调用/usage 账本与任务状态
`spent_tokens`/`cache_hit_rate` 一致；`sujinn-engine` 的测试覆盖：lease 只拿剩余 token 预算、
token 预算耗尽、尝试数耗尽、超出预算后拒绝新尝试。

## 4. 尚未完成

- 并发预留/在途调用账本，保证多个同时模型请求也不会略超 token 预算；
- App 原生 token proxy、Keystore、用户登录/订阅校验和 token 自动过期；
- 云端网关的账号鉴权、KMS、限流、撤销/审计、账单对账；
- DSH/Worker 的完整编排接线：当前引擎组件尚未被 Android App/DSH 启动流程
  调用；本机和评测路径仍是兼容旧 eval token 的开发模式。
