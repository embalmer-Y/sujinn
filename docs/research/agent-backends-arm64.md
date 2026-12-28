# ARM Linux 运行时中的其他 Agent 后端（验证记录）

> 日期：2026-12-28（Asia/Shanghai）。状态：**验证记录**，不是产品承诺；v1 仍只交付 DSH。
> 目的：确认手机内 Linux 运行时能否安装其他 AI Agent 客户端，以及它们能否作为 sujinn 的未来后端。

## 结论

**能安装，但不能因此直接当成消费版后端。**

- 手机运行时是普通的 aarch64 Ubuntu 24.04 用户空间；Node、Python、Rust、Go 的 CLI Agent 只要能拿到 arm64 构建或源码包，就可以安装和启动。
- 本机实测环境：当前 DSH 所在的 Ubuntu 24.04（aarch64、glibc 2.39、Node 24.22.3、Python 3.12.15），运行在 Android 6.6 内核的 proot 中，**不是最终 tawcroot**。
- 实测（只验证安装和启动，没有真实模型 key）：
  - `@openai/codex` 0.180.0（Apache-2.0，原生 arm64）安装成功，`codex --version` 输出 `codex-cli 0.180.0`；安装后约 417 MB。
  - `opencode-ai` 1.19.6（MIT，原生 arm64）安装成功，`opencode --version` 输出 `1.19.6`，自带 `opencode acp`；安装后约 204 MB。
- 二者合计约 620 MB，是未来多后端必须面对的包体和存储成本。
- **Codex 自带 Linux 沙箱在当前环境不可用**：`codex sandbox linux -- /bin/echo hi` 报 `error building bubblewrap command: cannot establish app-server socket mount isolation`。这说明不能依赖 Agent 自带的沙箱来替代 sujinn 的权限与工具策略。

## 候选 Agent（2026-12-28 查询）

| Agent | 版本 | 许可 | arm64 情况 | ACP | 观察 |
| --- | --- | --- | --- | --- | --- |
| Codex CLI | 0.180.0 | Apache-2.0 | 原生 arm64；已安装并启动 | 需适配器 `@zed-industries/codex-acp` | 自带沙箱在本环境失败；体积约 417 MB |
| OpenCode | 1.19.6 | MIT | 原生 arm64；已安装并启动 | 内置 `opencode acp` | 体积约 204 MB；适合做第二后端 spike |
| Claude Code | 2.1.358 | 专有 | arm64 包存在（约 350 MB）；未安装 | 适配器存在 | 不可作为厂商代付套餐的默认可分发后端 |
| Gemini CLI | 0.74.1 | Apache-2.0 | Node >= 20；未安装 | 有 `--acp` 模式（官方文档） | 解包约 122 MB；Node 应用 |
| Qwen Code | 0.32.0 | Apache-2.0 | Node >= 22；有 arm64 可选依赖；未安装 | 有 `qwen --acp` / `qwen serve` | 解包约 173 MB；CLI ACP 已稳定，serve 仍标实验 |
| Goose | 1.64.0 | Apache-2.0 | GitHub 发布 aarch64 gnu/musl 和 `goose-acp`；未安装 | 有独立 ACP 构建 | 体积、工具面、网关接入待验证 |
| Aider | 0.86.2 | Apache-2.0 | PyPI 可装；未安装 | 未确认 | 需要进程/SDK 适配器 |
| Cline CLI | 0.0.13 | Apache-2.0 | 有 arm64 可选包；未安装 | 未确认 | 版本很早期，待成熟 |
| Crush | 1.2.1 | FSL-1.1-MIT | npm 可装；未安装 | 未确认 | 不是 OSI 开源，商业分发需单独评估 |
| Copilot CLI | 1.0.129 | 专有 | 有 arm64 包；未安装 | 未确认 | 依赖用户订阅登录，不适合作为厂商代付默认后端 |

查询依据：npm 元数据、PyPI、GitHub Release，以及官方 ACP 文档（[OpenCode](https://opencode.ai/docs/acp)、[Gemini CLI](https://geminicli.com/docs/cli/acp-mode)、[Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/settings/)）。

## 为什么“能装”不等于“能接入”

1. **工具面**：这些 Agent 都自带 shell、文件、网页或网络工具，而消费版 sujinn 的目标是固定工具、无任意 shell。接入前必须验证能禁用其原生工具，只保留 sujinn 工具（或全部映射到审批），否则会绕过现有安全设计。
2. **模型与计费**：消费版的模型访问走云网关 + 任务短期令牌。后端必须支持指向自定义 OpenAI 兼容端点或由网关注入其供应商协议；**不能用用户自己的 Claude/ChatGPT 订阅账号替厂商套餐付费**。成本仍以网关按任务令牌记录为准。
3. **沙箱与权限**：Android 上没有可用的任务级沙箱；当前验证环境（proot）没有 bwrap/namespaces，tawcroot 的沙箱能力仍需在 R1 验证。Agent 自带的沙箱（Codex 已实测失败）不能作为安全依赖；需要后端把命令/文件/外网/删除等动作交给 sujinn 审批和策略引擎。
4. **许可证与 ToS**：Apache/MIT 的开源 CLI 才可以考虑随 App 分发；Claude Code、Copilot、Cursor、Amp 等专有客户端受分发和账号条款限制，不适合打包进厂商代付的消费版。Crush 的 FSL 不是 OSI 开源，需单独评估。tawc 的 GPL 与 sujinn 的许可证方案仍是上线门禁。
5. **上下文和记忆**：ACP 标准化会话与工具调用，但不标准化 sujinn 的 Task Playbook 注入。每个后端都要验证记忆注入位置、token 预算、验收与失败重试的对接方式。
6. **体积**：实测两个 Agent 约 620 MB；每个后端通常 100–400 MB。当前目标 rootfs/APK 约 1 GB，不可能同时塞入多个；要么构建时选一个默认后端，要么另做签名、审核、回滚的按需下载机制。

## 推荐设计

- 引擎定义稳定的 `AgentBackend` 接口：能力探测、会话启动/恢复、prompt/事件流、取消、权限/工具桥、模型端点、用量、产物映射。现有 `AgentAdapter` 只有 `id/detect/start`，不够支撑长期会话和多后端。
- v1 只交付 DSH；通过接口接入，避免把引擎写死到 DSH 内部协议。DSH 仍是默认后端，因为已经有手机运行验证和（待验证的）工具面裁剪方案。
- R1 用 **OpenCode ACP** 做第二后端 spike（不发布）：MIT、内置 ACP、无厂商订阅依赖。检查它能否禁用原生工具、指向云网关、逐次审批、正确映射任务和产物。
- 消费版**不开放用户在 guest 里任意安装/切换 Agent**；后端由 sujinn 审核，随版本或签名渠道交付。当前“不运行时下载可执行代码”的规则优先，所以未来后端默认走构建时打包；若要做在线增包，需要单独设计和决定。
- **只换模型供应商不需要新增 Agent 后端**：模型网关/provider 适配即可。多后端的价值是降低对单一 harness 的依赖，不改变一个主 Bot 的产品面。

## 尚未验证

- tawcroot 下的安装/启动与内存占用（本次是 proot）。
- 任何真实模型调用、网关 token、成本记录。
- 每个后端的原生工具禁用、审批回调、取消、恢复、记忆注入。
- 自定义模型端点和任务令牌兼容性。
- 许可证/ToS 的正式法律意见。
