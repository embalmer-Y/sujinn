# ARM Linux 运行时中的其他 Agent 后端（验证记录）

> 日期：2026-12-28（Asia/Shanghai）。状态：**验证记录**，不是产品承诺；默认路径仍以 DSH 为主，可选 CLI 按 design-v2 §5.4 处理（R2 内测前移）。
> 目的：确认手机内 Linux 运行时能否安装其他 AI Agent 客户端，以及它们能否作为 sujinn 的未来后端。

## 结论

**能安装，但不能因此直接当成消费版后端。**

- 手机运行时是普通的 aarch64 Ubuntu 24.04 用户空间；Node、Python、Rust、Go 的 CLI Agent 只要能拿到 arm64 构建或源码包，就可以安装和启动。
- 本机实测环境：当前 DSH 所在的 Ubuntu 24.04（aarch64、glibc 2.39、Node 24.22.3、Python 3.12.15），运行在 Android 6.6 内核的 proot 中，**不是最终 tawcroot**。
- 本次实测（只验证安装和启动，没有真实模型 key；ACP 只做启动冒烟，未做完整握手）：
  - `@openai/codex` 0.180.0（Apache-2.0，原生 arm64）安装成功，`codex --version` 输出 `codex-cli 0.180.0`；安装后约 417 MB。
  - `opencode-ai` 1.19.6（MIT，原生 arm64）安装成功，`opencode --version` 输出 `1.19.6`，自带 `opencode acp`；安装后约 204 MB。
  - `@qwen-code/qwen-code` 0.32.0（Apache-2.0，Node >= 22，含 arm64 原生依赖）安装成功，`qwen --version` 输出 `0.32.0`；约 186 MB。帮助中有 `--acp`、`--openai-base-url`、`--openai-api-key`、`--auth-type openai`、`--allowed-tools`、`--exclude-tools`、`--max-tool-calls`、`--approval-mode` 等入口。
  - `@tencent-ai/codebuddy-code` 2.192.0（WorkBuddy Code CLI，原 CodeBuddy Code；Node 18.20+，含 arm64 sandbox 组件）安装成功，`codebuddy --version` 输出 `2.192.0`；约 344 MB。帮助中有 `--acp`、`--serve`、`--tools`、`--allowedTools`/`--disallowedTools`、`--mcp-config`、`--strict-mcp-config`；官方文档支持用 `~/.codebuddy/models.json` 配自定义 OpenAI 兼容模型。
- 四者分两次安装：Codex + OpenCode 约 620 MB，Qwen Code + WorkBuddy Code 约 731 MB（其中 Qwen 包 186 MB、WorkBuddy 包 344 MB，其余是共享依赖）；两次合计约 1.35 GB。这是未来多后端必须面对的包体和存储成本。
- **Codex 自带 Linux 沙箱在当前环境不可用**：`codex sandbox linux -- /bin/echo hi` 报 `error building bubblewrap command: cannot establish app-server socket mount isolation`。这说明不能依赖 Agent 自带的沙箱来替代 sujinn 的权限与工具策略。
- **WorkBuddy 桌面端是另一形态**：官方文档的环境要求列的是统信 UOS / 银河麒麟桌面，同时提供其他 Linux 发行版的 ARM64 `.deb`；这是 GUI 工作台，本环境没有桌面，未安装验证。作为 Agent 后端应使用 WorkBuddy Code CLI。2026-12-15 腾讯宣布 CodeBuddy 更名为 WorkBuddy Code；到 2026-12-28，npm 包名和命令仍是旧的 `@tencent-ai/codebuddy-code` / `codebuddy` / `cbc`。

## 候选 Agent（2026-12-28 查询）

| Agent | 版本 | 许可 | arm64 情况 | ACP | 观察 |
| --- | --- | --- | --- | --- | --- |
| Codex CLI | 0.180.0 | Apache-2.0 | 原生 arm64；已安装并启动 | 需适配器 `@zed-industries/codex-acp` | 自带沙箱在本环境失败；体积约 417 MB |
| OpenCode | 1.19.6 | MIT | 原生 arm64；已安装并启动 | 内置 `opencode acp` | 体积约 204 MB；第二后端备选 |
| Qwen Code | 0.32.0 | Apache-2.0（仓库）；npm 元数据未声明 | Node >= 22；含 arm64 原生依赖；已安装并启动 | 内置 `qwen --acp` | 体积约 186 MB；支持自定义 OpenAI 端点与工具裁剪参数 |
| WorkBuddy Code CLI（原 CodeBuddy Code） | 2.192.0 | 包内 `LICENSE.txt` 为 MIT 文本；`package.json` 指向无许可声明的 README | Node 18.20+；含 arm64 组件；已安装并启动 | 内置 `codebuddy --acp` / `--serve` | 体积约 344 MB；支持自定义模型 `models.json` 与工具限制；许可证/服务条款待确认 |
| Claude Code | 2.1.358 | 专有 | arm64 包存在（约 350 MB）；未安装 | 适配器存在 | 不可作为厂商代付套餐的默认可分发后端 |
| Gemini CLI | 0.74.1 | Apache-2.0 | Node >= 20；未安装 | 有 `--acp` 模式（官方文档） | 解包约 122 MB；Node 应用 |
| Goose | 1.64.0 | Apache-2.0 | GitHub 发布 aarch64 gnu/musl 和 `goose-acp`；未安装 | 有独立 ACP 构建 | 体积、工具面、网关接入待验证 |
| Aider | 0.86.2 | Apache-2.0 | PyPI 可装；未安装 | 未确认 | 需要进程/SDK 适配器 |
| Cline CLI | 0.0.13 | Apache-2.0 | 有 arm64 可选包；未安装 | 未确认 | 版本很早期，待成熟 |
| Crush | 1.2.1 | FSL-1.1-MIT | npm 可装；未安装 | 未确认 | 不是 OSI 开源，商业分发需单独评估 |
| Copilot CLI | 1.0.129 | 专有 | 有 arm64 包；未安装 | 未确认 | 依赖用户订阅登录，不适合作为厂商代付默认后端 |

查询依据：npm 元数据、PyPI、GitHub Release，以及官方文档（[OpenCode](https://opencode.ai/docs/acp)、[Gemini CLI](https://geminicli.com/docs/cli/acp-mode)、[Qwen Code](https://qwenlm.github.io/qwen-code-docs/en/users/configuration/settings/)、[WorkBuddy Code 安装](https://www.codebuddy.cn/docs/cli/installation)、[WorkBuddy Code ACP](https://www.workbuddy.cn/docs/cli/acp)、[WorkBuddy Code 认证](https://www.codebuddy.cn/docs/cli/iam)、[WorkBuddy Code 自定义模型](https://www.workbuddy.cn/docs/cli/models)）。Qwen Code 的 Apache-2.0 来自 [GitHub 仓库](https://github.com/QwenLM/qwen-code)。

## 为什么“能装”不等于“能接入”

1. **工具面**：这些 Agent 都自带 shell、文件、网页或网络工具，而消费版 sujinn 的目标是固定工具、无任意 shell。Qwen Code 和 WorkBuddy Code CLI 都提供了工具允许/排除参数（Qwen：`--allowed-tools`/`--exclude-tools`/`--max-tool-calls`；WorkBuddy：`--tools`/`--allowedTools`/`--disallowedTools`/`--strict-mcp-config`），但**还没有做“禁用到只剩 sujinn 工具”的端到端验证**，接入前必须验证，否则会绕过现有安全设计。
2. **模型与计费**：消费版的模型访问走云网关 + 任务短期令牌。Qwen Code 有 `--openai-base-url`/`--openai-api-key`，WorkBuddy Code CLI 可通过 `models.json` 指向 OpenAI 兼容端点；都仍需实测与 sujinn 网关、逐任务令牌、预算和 usage 回传的配合。**不能用用户自己的 Claude/ChatGPT 订阅账号替厂商套餐付费**。成本仍以网关按任务令牌记录为准。
3. **沙箱与权限**：Android 上没有可用的任务级沙箱；当前验证环境（proot）没有 bwrap/namespaces，tawcroot 的沙箱能力仍需在 R1 验证。Agent 自带的沙箱（Codex 已实测失败）不能作为安全依赖；需要后端把命令/文件/外网/删除等动作交给 sujinn 审批和策略引擎。
4. **许可证与 ToS**：Qwen Code 仓库是 Apache-2.0，许可证最清楚；Claude Code、Copilot、Cursor、Amp 等专有客户端不适合打包进厂商代付的消费版。**WorkBuddy Code CLI 的许可证口径不一致**：包内 `LICENSE.txt` 是标准 MIT 文本（Copyright 2023 Tencent Cloud），但 `package.json` 写的是“SEE LICENSE IN README.md”，README 没有许可声明；同时官方服务协议另有限制。App 内点击下载能降低再分发风险，但集成条款/ToS 仍需确认；在法务确认前不进服务目录。Crush 的 FSL 也不是 OSI 开源，需单独评估。tawc 的 GPL 与 sujinn 的许可证方案仍是上线门禁。
5. **上下文和记忆**：ACP 标准化会话与工具调用，但不标准化 sujinn 的 Task Playbook 注入。每个后端都要验证记忆注入位置、token 预算、验收与失败重试的对接方式。
6. **体积**：实测两次安装分别约 620 MB 和 731 MB；每个后端包体通常 100–400 MB。当前目标 rootfs/APK 约 1 GB，不可能同时塞入多个；要么构建时选一个默认后端，要么另做签名、审核、回滚的按需下载机制。

## 推荐设计

- 引擎定义稳定的 `AgentBackend` 接口：能力探测、会话启动/恢复、prompt/事件流、取消、权限/工具桥、模型端点、用量、产物映射。现有 `AgentAdapter` 只有 `id/detect/start`，不够支撑长期会话和多后端。
- v1 只交付 DSH；通过接口接入，避免把引擎写死到 DSH 内部协议。DSH 仍是默认后端，因为已经有手机运行验证和（待验证的）工具面裁剪方案。
- R1 第二后端优先选 **Qwen Code**（Apache-2.0、内置 ACP、自定义 OpenAI 端点和工具裁剪参数已在帮助中出现），OpenCode 作为备选；由开发者在开发机临时下载，不进入仓库/APK/rootfs。检查它能否禁用原生工具、指向云网关、逐次审批、正确映射任务和产物。WorkBuddy Code CLI 技术条件也基本满足，但许可证/ToS 确认前不进目录；WorkBuddy 桌面端不作为后端。
- 消费版**不预装、不镜像第三方 CLI**；用户在 App 内点击、从官方源下载审核目录中的服务，允许自有账号，并自行接受厂商许可；sujinn 只提供目录、安装器、适配器和隔离（详见 design-v2 §5.4）。不开放任意 URL/任意包；App 内下载不自动解决集成条款、ToS、商标和商店政策。
- **只换模型供应商不需要新增 Agent 后端**：模型网关/provider 适配即可。多后端的价值是降低对单一 harness 的依赖，不改变一个主 Bot 的产品面。

## 尚未验证

- tawcroot 下的安装/启动与内存占用（本次是 proot）。
- 任何真实模型调用、网关 token、成本记录。
- 每个后端的 ACP 完整握手、原生工具禁用、审批回调、取消、恢复、记忆注入。
- Qwen Code / WorkBuddy Code 自定义模型端点与 sujinn 任务令牌的兼容性。
- WorkBuddy Code CLI 许可证口径、WorkBuddy 桌面端是否仅作为 GUI 前端，以及两者的正式法律意见。
- WorkBuddy 桌面端在 Ubuntu/UOS 上的实际安装（官方环境要求列 UOS/麒麟，但也提供其他 Linux 发行版 `.deb`；本环境无显示，未安装）。
- App 内点击下载流程、服务目录签名/校验、Service Manager、独立服务槽隔离、ACP 权限拦截、动态下载的 Android 商店政策，以及自有账号/BYOK 的计费口径。

## 参考

- [Qwen Code 仓库](https://github.com/QwenLM/qwen-code)（Apache-2.0）
- [WorkBuddy Code CLI 安装](https://www.codebuddy.cn/docs/cli/installation)、[认证](https://www.codebuddy.cn/docs/cli/iam)、[自定义模型](https://www.workbuddy.cn/docs/cli/models)、[ACP](https://www.workbuddy.cn/docs/cli/acp)
- [WorkBuddy 桌面端安装指南](https://cloud.tencent.cn/document/product/1831/134387)
- [CodeBuddy 更名 WorkBuddy Code（新华网，2026-12-16）](http://www.news.cn/sci-tech/20261216/453eee61df0f4a9684d7c9e485f9cc07/c.html)
- [腾讯云 CodeBuddy 许可及服务协议](https://www.workbuddy.cn/agreement/)
