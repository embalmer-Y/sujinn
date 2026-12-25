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
| `crates/sujinn-core/src/memory/**` | KiroCrew | `src/kiro_crew/vector_memory.py`、`vector_memory_constants.py`、`vector_memory_runtime/{semantic,episodic_search,episodic_write,lessons,lesson_write,text_scoring}.py`、`memory.py`、`history.py`、`history_consolidation_pass.py`、`embeddings_settings.py`、`embeddings_ollama.py`、`validation.py`、`lesson_validation.py` | Apache-2.0 | 已移植（M5，做了删减） |

只参考、不移植的：Orca 的应用层端到端加密与中继；KiroCrew 的 SSH 隧道加 iframe 代理。文档里写"参考"，不标成派生。

M3/M4 的编排器、任务调度、重试和 worktree 生命周期是 Rust 自研实现，只参考了 Orca 和 KiroCrew 的行为；没有创建 `sujinn-core/src/taskrunner.rs`。工作区模块用 git 命令行实现，也没有复制上游源码。

M5 的记忆模块移植了 KiroCrew 的键值校验、置信度门控、情景门槛与衰减公式、
MMR（Jaccard）、注入筛查正则、历史分层规则、教训去重和整合提示词的字段与上限。
没有移植的是：numpy/faiss 向量索引、进程内 llama.cpp 嵌入（sujinn 用可选的
HTTP 提供者和关键词回退）、V2 member store、FTS 之外的技能/钩子记忆，
以及上游按模型窗口计算的预算比例（sujinn 用设计 §11 的固定字符上限）。

M6 的设置、审计、密钥、审批、权限策略、预算和停滞监控是自研实现；`deploy/` 和
`Dockerfile` 按设计 §13 手写，没有复制 Orca 或 KiroCrew 的部署脚本。
