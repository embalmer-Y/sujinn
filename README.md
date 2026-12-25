# sujinn

多 Bot 智能体软件。用户只面对一个聊天窗口；主 Bot 规划任务、按需组建 Bot 团队并汇总结果。

- 设计文档：[docs/design-v1.md](docs/design-v1.md)
- 代码复用与来源：[CREDITS.md](CREDITS.md)、[docs/reuse-map.md](docs/reuse-map.md)
- 上游调研报告：[docs/research/](docs/research/)

## 当前状态

M0（骨架）已完成：RPC、事件日志、健康检查、stub 主 Bot、`sujinn` 命令行。

M1 已完成：配对与认证；DSH 的 ACP 适配器（每次启动用 Cordis patch 注入系统提示和沙箱模式）；Lead 会话（长期会话、`session/resume` 续接、回复经事件推送）；浏览器聊天页。

M2 已完成：`sujinn-mcp` 给主 Bot 提供编排工具（建 Bot、建任务、验收/返工）；服务端编排器按依赖和单写者规则自动派发子任务，跑完唤醒主 Bot；子任务的结果、会话 id 落库，可以续接返工。

M3 已完成：任务计划按复杂度（trivial / simple / moderate / complex）校验团队和子任务规模；暂停、恢复、取消任务；失败自动重试（上限可配）；服务重启后把运行中的子任务标为中断；主 Bot 的系统事件按 2 秒防抖合并；浏览器聊天页加了任务看板（任务卡、子任务状态、spec、失败原因、运行中 worker 的文本）；命令行加了 `sujinn tasks`。

M4 已完成：git 仓库项目的每个任务在独立 worktree 和分支里执行。主 Bot 可以在任务完成后看 diff、让用户选择合并到 base 分支、保留分支或丢弃；冲突时任务暂停并保留 worktree。支持 `projects.*` 项目和 `tasks.diff` / `tasks.merge`；任务看板显示分支和改动；worktree 支持共享软链目录和复制的被忽略文件。

## 构建与运行

需要 Rust 工具链和 C 编译器（rusqlite 内置 SQLite）。

```bash
cargo build
cargo test

# 服务端：数据目录默认 ~/.sujinn，可用 SUJINN_HOME 或 --home 指定
cargo run -p sujinn-server -- serve

# 客户端
cargo run -p sujinn-cli -- status
cargo run -p sujinn-cli -- send "你好"
cargo run -p sujinn-cli -- watch
cargo run -p sujinn-cli -- tasks list
cargo run -p sujinn-cli -- projects list
# 对一个 git 任务查看改动，再由用户决定合并 / 保留分支 / 丢弃
cargo run -p sujinn-cli -- tasks diff <task-id>
cargo run -p sujinn-cli -- tasks merge <task-id> --action merge

# 远程设备：先在服务端生成配对链接，再在客户端换票
cargo run -p sujinn-server -- pair
cargo run -p sujinn-cli -- pair 'sujinn://pair?endpoint=ws://host:8787/rpc&ticket=...'

# 浏览器聊天页（先构建；服务端默认从 ./web/dist 提供服务）
cd web && pnpm install && pnpm build
# 在服务端生成配对链接，用浏览器打开其中的 http://.../#pair=... 链接
```

默认只监听 loopback。远程访问要加 `--bind <内网或 Tailscale 地址> --allow-insecure`；公网源地址还要加 `--allow-public`。

主 Bot 默认用 `dsh` 后端（需要本机有 `dsh` 并在它的 Models 页或环境变量里配好模型密钥）；没有 `dsh` 时自动退回 `stub`（原样回显）。可用 `--lead stub|dsh` 指定。DSH 每轮执行都写一份私有 Cordis patch，不改用户的 DSH profile。

主 Bot 的编排工具来自同目录的 `sujinn-mcp`（`cargo build` 会一起构建）；找不到时会警告，主 Bot 只能聊天。可以用 `SUJINN_MCP_BIN` 指定路径。这个 MCP 进程拿的是受限令牌（只能调项目、Bot、任务和子任务方法），不是本机全权令牌。

任务工作区：cwd 在 git 仓库里的任务会自动登记项目并创建 worktree（`$SUJINN_HOME/worktrees/<project>/<task-slug>`，分支 `<workspace.branch_prefix><task-slug>`，默认 `sujinn/`）；普通文件夹任务原地执行。worker 不提交，服务端在任务验收后把 worktree 的改动提交到任务分支；全部子任务通过后任务进入 `awaiting_merge`，由用户选择合并、保留分支或丢弃。`workspace.worktree_root`、`workspace.branch_prefix`、`workspace.cleanup_days`（默认 7 天）可配置；合并后的分支到期后自动清理。共享 `shared_dirs` 用软链、`copy_files` 用复制，都要求在 `projects.configure` 时确认是 gitignore 路径。

## MCP 工具

| 工具 | 作用 |
|---|---|
| `bot_list` `bot_create` `bot_update` `bot_archive` | 管理长期存在的 Bot（角色、提示词、权限、后端） |
| `project_list` `project_add` `project_configure` | 登记项目，设置 worktree 起点 base_ref、共享软链目录和复制文件 |
| `task_create` `task_get` `task_list` | 创建任务（spec 加子任务 DAG）和查看状态 |
| `task_update_plan` `task_pause` `task_resume` `task_cancel` | 重规划、暂停、恢复、取消任务 |
| `task_diff` `task_merge` | 查看隔离分支的改动；合并、保留分支或丢弃（merge / keep / discard） |
| `subtask_get` `subtask_accept` `subtask_retry` `subtask_send` | 查看、验收通过、退回重做、补充要求 |

说明：M3 的任务创建后立即派发（审批闸门在 M6）；子任务在任务的 `cwd` 里直接执行（worktree 隔离在 M4）；主 Bot 和 worker 的 DSH 权限请求默认拒绝，等 M6 接入策略引擎。主 Bot 调 `task_create` 时 `complexity` 必填，系统按复杂度表校验（协议字段对旧客户端保持可选）；失败的子任务会自动重试，次数用 `limits.max_attempts` 配置（默认 2，含第一次）。
