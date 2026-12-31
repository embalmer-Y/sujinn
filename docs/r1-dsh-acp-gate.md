# R1-B1 阶段门禁：DSH ACP + 本地 mock 网关

- 日期：2026-12-31（Asia/Shanghai）
- 状态：**PASS**（真机）
- 设备：Xiaomi 15（`24129PN74C`），Android 17
- 结论：App 在真机内启动 Ubuntu rootfs 和 engine 后，`sujinnd` 选择了
  DSH lead（DSH 0.3.0-rc.2），并通过本地 mock 模型网关完成一轮真实聊天；
  没有调用真实付费模型。

## 范围

本阶段在 R1-A engine boot 之上增加：

- guest rootfs 内含 Node 24.22.3、DSH 0.3.0-rc.2（MIT）、DSH 的 `acp`
  profile、`sujinnd`、`sujinn-mcp`、`sujinn-gateway`。
- App `0.4.0` 启动 engine 时使用 `--lead dsh`。
- engine 支持通过环境变量注入 DSH provider；本地 mock gateway 在 guest 内
  监听 `127.0.0.1:8788`，提供 OpenAI 兼容的 `/v1/chat/completions`。
- DSH ACP 处理 `chat.send`，lead 的 MCP 服务器 `sujinn-mcp` 被启动。

**开发期专用**：`runtime/rootfs/start-sujinnd.sh` 是临时 wrapper，会启动本地
mock 网关并写入一个仅供开发的 dummy `SUJINN_GATEWAY_KEY`（不是真实密钥），
然后 exec `sujinnd.real`。这是为了让已经安装的 App 0.4.0 无需再次更新 APK
就能验证 DSH ACP。产品路径必须改为真实的模型网关和任务令牌，不能带这个
wrapper/dummy key。

**不在本阶段范围：** Worker 原生工具裁剪（固定工具/MCP 任务闭环）、
task_create/审批/交付物、真实 token 预算（gateway 以
`require_task_tokens=false` 运行）、FGS、SAF、Keystore、rootfs 打包与签名更新。

## 通过标准（全部满足）

1. R1-A 门禁仍通过：engine 就绪，`/api/health`、`/api/ready` 正常。
2. engine 启动日志同时出现：
   - `configured a DSH provider from environment provider=sujinn-gateway model=sujinn-dev base_url=http://127.0.0.1:8788/v1`
   - `lead backend: dsh version=Some("0.3.0-rc.2")`
3. 真机进程中有 `sujinnd.real` 和 `sujinn-gateway`；DSH lead 处理聊天时
   `sujinn-mcp` 也被启动。
4. 从宿主通过 `adb forward` + `sujinn` CLI 发送聊天，返回 mock 回复
   `sujinn dev gateway mock reply`，退出码 0；无崩溃。
5. 没有使用真实模型 API key；本地 gateway 没有 upstream 配置。
6. 同一套 provider 配置在宿主上用干净 DSH HOME 也通过
   `engine → DSH ACP → mock gateway` 聊天。

## 实测证据（2026-12-31）

- APK：`0.4.0`（versionCode 7）。
- rootfs：包含 Node 24.22.3、DSH 0.3.0-rc.2、DSH ACP profile、
  `sujinnd`（0.1.0）、`sujinn-mcp`、`sujinn-gateway`；tar 约 261MB，App 内
  解包约 859MB。
- engine 日志（令牌不展示）：
  ```text
  configured a DSH provider from environment provider=sujinn-gateway model=sujinn-dev base_url=http://127.0.0.1:8788/v1
  lead backend: dsh version=Some("0.3.0-rc.2")
  {"event":"sujinnd_ready","bind":"127.0.0.1","port":8787,...}
  ```
- 真机聊天命令（经 `adb forward` 到 engine；token 从运行元数据读取后只放
  环境变量，不写入文档）：
  ```bash
  SUJINN_SERVER=ws://127.0.0.1:18787/rpc \
  SUJINN_TOKEN="<runtime token>" \
  target/release/sujinn send "只回复 OK"
  ```
  输出：
  ```text
  sujinn dev gateway mock reply
  ```
- 进程：`com.sujinn.app` 下运行 `sujinnd.real` 与 `sujinn-gateway`；
  lead 启动时可看到 `sujinn-mcp` 被启动。
- 本地网关没有 upstream；`gateway-usage.db` 已生成（32KB），未出现真实付费
  模型调用。

## 复现

```bash
# 1. 构建 release 二进制与 App（App 0.4.0）
cargo build --release -p sujinn-server --bin sujinnd
cargo build --release -p sujinn-mcp -p sujinn-gateway -p sujinn-cli
cd apps/android && ANDROID_HOME=/opt/android-sdk ./gradlew --no-daemon :app:assembleDebug && cd ../..

# 2. 生成并推入含 Node/DSH/本地网关的 rootfs
runtime/rootfs/build-ubuntu-rootfs.sh
runtime/rootfs/push-rootfs.sh

# 3. engine 启动门禁
runtime/rootfs/verify-engine.sh

# 4. 真机 DSH 聊天（verify 脚本已建立 tcp:18787 -> tcp:8787）
TOKEN=$(adb shell "run-as com.sujinn.app cat files/rootfs-ubuntu/var/lib/sujinn/run/sujinnd.json" |
  python3 -c 'import sys,json; print(json.load(sys.stdin)["auth_token"])')
SUJINN_SERVER=ws://127.0.0.1:18787/rpc SUJINN_TOKEN="$TOKEN" \
  target/release/sujinn send "只回复 OK"
```

## 已知限制与注意

- rootfs 通过 adb/`run-as` 注入，尚未做到 App 自带或签名更新；卸载 App 会
  一并丢失 rootfs，需要重新推送。
- 无线调试端口会变化；ADB 断开后需要用户从无线调试主页提供当前连接端口。
  MIUI 的 `adb install` 需要手机确认；当前 0.4.0 为用户手动安装。
- `start-sujinnd.sh` 是开发期 wrapper，会写 dummy key 并启动本地 mock 网关；
  不能作为产品实现，产品必须接入云端模型网关/任务令牌，且长期密钥不入 guest。
- 当前 DSH ACP 的 lead 可以工作，但 Worker 的固定工具裁剪、任务编排、审批、
  交付物和 token 预算还未接入。

## 下一阶段（R1-B2）

1. 把 Worker 的 DSH 工具面切到固定工具/MCP，并完成一个真实文件任务的
   创建、审批、执行、验收和交付物导出。
2. gateway 启用任务令牌与累计 token 预算，engine 使用 App/控制面签发的短期
   令牌替换 dummy key。
3. 将 rootfs 变为可验证安装/更新包；加入 FGS、SAF、Keystore 和任务 UI。
4. 每次环境/启动改动继续回归 `runtime/rootfs/verify-engine.sh`，并重复本页的
   DSH 聊天门禁。
