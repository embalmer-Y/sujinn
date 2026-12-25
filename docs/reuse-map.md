# 代码复用对照表

状态：`计划中` → `已移植` → `已验证`（上游测试已移植并通过）。

基线提交：Orca `3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c`；KiroCrew `06b10fdac486116b50dc659533d8f291f7b12937`。

| sujinn 文件 | 上游 | 上游文件 | 许可 | 状态 |
|---|---|---|---|---|
| `crates/sujinn-proto/src/compat.rs` | Orca | `src/shared/remote-runtime/protocol/protocol-compat.ts`、`protocol-version.ts` | MIT | 已移植 |
| `crates/sujinn-core/src/auth.rs` | Orca | `src/main/runtime/rpc/server/pairing/pairing-ticket-exchange.ts`、`device-token-hash.ts`、`device-registry.ts` | MIT | 已移植 |
| `crates/sujinn-proto/src/pairing.rs` | Orca | `src/shared/remote-runtime/pairing/pairing.ts`、`web-origin-security.ts`（fragment 放配对信息） | MIT | 已移植 |
| `crates/sujinn-server/src/conn.rs`（握手与版本拒绝，调用 `sujinn-proto::compat`） | Orca | `src/shared/remote-runtime/protocol/protocol-compat.ts` | MIT | 已移植 |
| `crates/sujinn-server/src/state.rs`（源地址、Host、Origin 准入） | Orca | `src/main/runtime/rpc/transports/websocket/source-admission/*` | MIT | 参考，未逐行移植 |
| `crates/sujinn-server/src/conn.rs`（握手限时、连接上限、关闭码） | Orca | `src/main/runtime/rpc/server/runtime-rpc-lifecycle.ts` | MIT | 参考，未逐行移植 |
| `crates/sujinn-adapters/src/dsh.rs` | Orca | `src/main/dsh/dsh-acp-launch-spec.ts`、`src/main/acp/**` | MIT | 已移植 |
| `crates/sujinn-adapters/src/launch.rs` | Orca | `src/main/dsh/dsh-acp-launch-spec.ts` 的 `deliverDshInstructions` 与 `acp/launch` 的启动 patch | MIT | 已移植 |
| `crates/sujinn-core/src/workspace.rs` | Orca | `src/main/git/worktrees/**`、`src/shared/worktree/**` | MIT | 计划中（M4） |
| `crates/sujinn-server/src/orchestrator.rs` | Orca | `src/main/runtime/orchestration/**`（只参考实体模型与调度语义，未移植代码） | MIT | 参考，未逐行移植 |
| `crates/sujinn-core/src/orchestrator/**` | Orca | `src/main/runtime/orchestration/**` | MIT | 计划中（M3） |
| `crates/sujinn-core/src/memory/**` | KiroCrew | `src/kiro_crew/vector_memory*.py`、`embeddings*.py`、`history_consolidation*.py` | Apache-2.0 | 计划中（M5） |
| `crates/sujinn-core/src/taskrunner.rs` | KiroCrew | `src/kiro_crew/taskrunner.py`、`src/kiro_crew/taskrunner_parts/*` | Apache-2.0 | 计划中（M3） |
| `crates/sujinn-server/src/auth.rs` | KiroCrew | `src/kiro_crew/dashboard/server.py`、`dashboard/token_auth*.py`、`dashboard/ws.py` | Apache-2.0 | 计划中（M1） |

只参考、不移植的：Orca 的应用层端到端加密与中继；KiroCrew 的 SSH 隧道加 iframe 代理。文档里写"参考"，不标成派生。
