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
| `crates/sujinn-core/src/workspace.rs` | Orca | `src/main/git/worktrees/**`、`src/shared/worktree/**` | MIT | 参考，未逐行移植（M4 自研，git 命令行实现） |
| `crates/sujinn-server/src/orchestrator.rs` | Orca | `src/main/runtime/orchestration/**`（只参考实体模型与调度语义，未移植代码） | MIT | 参考，未逐行移植 |
| `crates/sujinn-core/src/memory/**` | KiroCrew | `src/kiro_crew/vector_memory*.py`、`embeddings*.py`、`history_consolidation*.py` | Apache-2.0 | 计划中（M5） |

只参考、不移植的：Orca 的应用层端到端加密与中继；KiroCrew 的 SSH 隧道加 iframe 代理。文档里写"参考"，不标成派生。

M3/M4 的编排器、任务调度、重试和 worktree 生命周期是 Rust 自研实现，只参考了 Orca 和 KiroCrew 的行为；没有创建 `sujinn-core/src/taskrunner.rs`。工作区模块用 git 命令行实现，也没有复制上游源码。
