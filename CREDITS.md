# 致谢与来源

sujinn 的部分实现移植自下列开源项目。逐文件的对应关系见 `docs/reuse-map.md`。
移植指把上游 TypeScript 或 Python 的逻辑改写成 Rust，并连同上游的测试一起移植。

## Orca

- 仓库：<https://github.com/stablyai/orca>
- 基线提交：`3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c`（2026-12-25）
- 许可：MIT，Copyright (c) 2026 Lovecast Inc.，全文见 `licenses/orca-LICENSE.txt`
- 派生文件：`crates/sujinn-proto/src/compat.rs`、`crates/sujinn-core/src/auth.rs`、
  `crates/sujinn-adapters/src/launch.rs`、`crates/sujinn-adapters/src/dsh.rs`

## KiroCrew

- 仓库：<https://github.com/kirodotdev/KiroCrew>
- 基线提交：`06b10fdac486116b50dc659533d8f291f7b12937`（2026-12-25）
- 许可：Apache-2.0，Copyright Amazon.com, Inc. or its affiliates.
- 许可全文：`licenses/kirocrew-LICENSE.txt`；`licenses/kirocrew-NOTICE.txt` 是上游的 NOTICE。
- 派生文件：`crates/sujinn-core/src/memory/`（六层记忆、打分、注入筛查、
  嵌入提供者、整合器）以及 `crates/sujinn-core/src/memory/history.rs`
  里的历史分层和文件布局。移植时做了删减：没有 numpy/faiss、没有进程内
  llama.cpp、没有 V2 member store。

## 第三方 crate

见各 crate 的 `Cargo.toml` 和 `Cargo.lock`。
