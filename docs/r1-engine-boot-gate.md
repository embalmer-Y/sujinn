# R1-A 阶段门禁：Engine boot

> 后续 R1-B1 已把 Node/DSH/本地 mock 网关加入 rootfs，rootfs 大小和启动
> wrapper 见 [R1-B1 门禁](r1-dsh-acp-gate.md)。本页保留 R1-A 阶段的验收记录；
> `runtime/rootfs/verify-engine.sh` 仍是回归门禁。

- 日期：2026-12-31（Asia/Shanghai）
- 状态：**PASS**（真机）
- 设备：Xiaomi 15（`24129PN74C`），Android 17
- 结论：App 在真机上通过 tawcroot 启动 Ubuntu 24.04.5 arm64 rootfs，并在
  guest 内启动 `sujinnd`；`sujinnd_ready` 输出、运行元数据、HTTP 健康检查
  和进程存活全部通过。

## 范围

本阶段验证的是**环境与 engine 守护进程**：

- 可运行的 engine 守护进程是 `sujinnd`（`crates/sujinn-server`）；
  `sujinn-engine` 目前仍是库，不是独立二进制。
- Ubuntu 24.04.5 base arm64 rootfs 放在 App 私有目录；App 用
  `libtawcroot.so` 启动它。
- `sujinnd` 以 `--lead stub` 启动，数据目录为 `/var/lib/sujinn`。
- rootfs 目前通过 adb + `run-as` 推入 App 私有目录，尚未打进 APK 或由签名包
  下载；这是开发期 provisioning，不是产品分发路径。
- `sujinnd` 目前是 App 的子进程，没有 FGS；App 进入后台后系统仍可能回收它，
  后台常驻/通知/FGS 属于下一阶段。

**不在本阶段范围：** DSH lead/ACP、模型调用、固定工具/MCP 任务闭环、
任务令牌代理、SAF/FGS、Keystore、rootfs 打包与签名更新。DSH 接入是下一阶段
R1-B。

## 通过标准（全部满足）

1. App 私有目录存在 Ubuntu 24.04 rootfs，`/bin/bash`、
   `/opt/sujinn/bin/sujinnd` 可执行。
2. App 启动 guest 后，`sujinnd` 输出 `sujinnd_ready` JSON，包含 bind、port、
   socket、protocol、version。
3. guest 的 `/var/lib/sujinn/run/sujinnd.json` 写入成功，字段包含 pid、bind、
   port、socket、protocol、version；令牌不在文档/日志中展示。
4. 从宿主经 `adb forward` 访问：
   - `GET /api/health` → `200`，`status=ok`
   - `GET /api/ready` → `200`，正文 `ready`
5. 真机进程列表可见 `sujinnd`，App 界面显示 `engine 就绪`，无崩溃。
6. 重跑门禁脚本可重复启动/通过；停止 App 后 engine 退出。

## 实测证据（2026-12-31）

- APK：`0.3.0`（versionCode 6）。
- rootfs：`ubuntu-base-24.04.5-base-arm64.tar.gz`，打包产物约 43MB，App 内解包
  约 142MB（含 MCP）。
- engine：release `sujinnd` 24,636,336 字节、`sujinn-mcp` 10,090,912 字节；
  `sujinnd` 启动版本 `0.1.0`，protocol `1`。
- 启动日志：
  ```json
  {"event":"sujinnd_ready","bind":"127.0.0.1","port":8787,"socket":"/var/lib/sujinn/run/sujinnd.sock","protocol":1,"version":"0.1.0"}
  ```
- 健康检查：
  - `/api/health` → `{"status":"ok","version":"0.1.0","protocol":1,"uptime_secs":...}`
  - `/api/ready` → `ready`
- 进程：`com.sujinn.app` 下有子进程 `sujinnd`（一次通过记录 PID
  `11544 → 11603`；PID 为当次运行值，仅作记录）。
- UI：`状态: engine 就绪`，输出区显示 `sujinnd_ready` JSON。
- 门禁脚本：
  ```bash
  runtime/rootfs/verify-engine.sh
  ```
  输出 `R1-A engine boot gate: PASS`。
- 停止验证：`adb shell am force-stop com.sujinn.app` 后进程列表不再出现
  `sujinnd`；重新执行门禁脚本再次通过。

## 过程中发现并处理的坑

1. **缺少 CA 证书**：第一次启动时 `sujinnd` 在 `reqwest Client::new`
   panic：`No CA certificates were loaded from the system`。Ubuntu base 不包含
   `ca-certificates`；rootfs 构建脚本补入 `/etc/ssl/certs/ca-certificates.crt`
   后通过。产品 rootfs 构建应把 `ca-certificates` 作为正式包安装。
2. **App 数据目录不能创建硬链接**：`run-as` 下 `ln` 返回 `Permission denied`，
   Android toybox tar 解包硬链接失败。rootfs tar 使用 `--hard-dereference`，
   把硬链接文件存为副本；符号链接保持原样，解包无错误。
3. **系统设置页 UI 自动化受限**：DSH 手机操控只能读系统设置页，不能点击/输入；
   因此引擎启动验证使用 App 的调试 intent extra，而不是模拟点击。
4. 本机 `adb shell input tap` 被拒绝（`INJECT_EVENTS`），后续 UI 测试需要
   App 测试入口、instrumentation 或手机操控。
5. 初始 rootfs 没放 `sujinn-mcp` 时，`sujinnd` 会警告 lead 没有编排工具；
   `sujinn-mcp` 已随 rootfs 放入 `/opt/sujinn/bin/`，本次最终验证不再出现该警告。

## 复现

```bash
# 1. 构建 engine 与 APK
cargo build --release -p sujinn-server --bin sujinnd
cargo build --release -p sujinn-mcp
cd apps/android && ANDROID_HOME=/opt/android-sdk ./gradlew --no-daemon :app:assembleDebug && cd ../..

# 2. 生成并推入 Ubuntu rootfs
runtime/rootfs/build-ubuntu-rootfs.sh
adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
runtime/rootfs/push-rootfs.sh

# 3. 启动并验证
runtime/rootfs/verify-engine.sh
# 停止
adb shell am force-stop com.sujinn.app
```

## 后续（R1-B）

R1-B1（DSH ACP + 本地 mock 网关）已于 2026-12-31 通过，见
[R1-B1 门禁](r1-dsh-acp-gate.md)。仍待办：

1. Worker 固定工具/MCP 任务闭环、任务令牌预算和 App 任务 UI。
2. 接通 `sujinn-mcp` 与固定工具，完成一个文件任务的审批/验收/交付。
3. 把 rootfs 变为 App 可验证安装/更新的包（版本槽、SHA-256、回滚），增加
   FGS、SAF、Keystore 和任务令牌代理。
4. 继续保留 `runtime/rootfs/verify-engine.sh` 作为回归门槛；R1-B 通过时必须
   同时回跑此脚本。
