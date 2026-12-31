# Sujinn Android App

这是 R1 的最小 Android 工程。当前用于验证手机内工具链，以及 **tawcroot 在
App 内启动 guest** 的 smoke；还没有 engine、ACP/IPC、SAF、FGS、权限审批或
真实任务界面。

当前界面：

- “运行 guest hello”：启动 guest 里的 `/bin/hello`，显示输出和退出码
- “启动常驻 guest”/“停止 guest”：启动 `/bin/hold` 后停止，用于生命周期
  测试

## 构建

本机已验证的工具链：

- OpenJDK 17
- Gradle 9.9.4（wrapper 使用 `distributionSha256Sum` 校验）
- Android Gradle Plugin 9.5.3
- Android SDK Platform 37.2、Build-Tools 37.0.0
- Kotlin 2.2.10（AGP 9 内置 Kotlin）与 Compose BOM 2026.12.00
- `compileSdk=37.2`、`targetSdk=36`、`minSdk=29`
- Android NDK 31.0.16996043（r31-beta1，Linux ARM64 主机包）

在仓库根目录执行：

```bash
cd apps/android
ANDROID_HOME=/opt/android-sdk ./gradlew --no-daemon :app:assembleDebug
```

Wrapper 固定 Gradle 9.9.4，并带 SHA-256 校验。当前仓库里的发行包 URL 指向
腾讯镜像，因为本机从 `services.gradle.org` 下载极慢；如需官方源可替换
`gradle/wrapper/gradle-wrapper.properties` 的 `distributionUrl`，保留校验和。

产物：

```text
apps/android/app/build/outputs/apk/debug/app-debug.apk
```

本机已验证 APK 生成、包名 `com.sujinn.app`、minSdk 29、targetSdk 36 和 v2 debug
签名。用户已在真机手动安装并启动过最初的纯 Compose smoke（2026-12-29）；
用户已安装当前含 tawcroot 的 smoke APK，并报告 App 正常工作（2026-12-30）。
2026-12-31 又通过无线 adb 安装 `0.2.3`（versionCode 5），自动验证了
guest hello（`exit=0`）和 hold 的停止流程（退出码 143）。
随后安装 `0.3.0`（versionCode 6），增加 Ubuntu 24.04 rootfs 中的
`sujinnd` 启动入口，R1-A engine boot 门禁通过。
2026-12-31 手动安装 `0.4.0`（versionCode 7），lead 切换为 DSH；真机验证
`lead backend: dsh 0.3.0-rc.2`，并通过本地 mock 网关完成一次 DSH ACP 聊天，
R1-B1 门禁通过。
`0.5.0`（versionCode 8）加入最小任务面板：通过 OkHttp WebSocket/JSON-RPC
连接本机 engine，创建 Bot 和示例任务、轮询状态、验收并读取 `done.txt`。
`0.5.1` 增加自动验收调试入口；`0.5.2` 补 `INTERNET` 权限并允许本地明文
loopback（缺权限时 Android 17 报 `socket failed: EPERM`）；`0.5.3`
（versionCode 11）加入状态栏/导航栏安全区，避免标题被系统栏遮挡；`0.5.4`
（versionCode 12）加入任务计划审批：默认 `approval.policy=plan`，任务创建后
需点击“批准计划”，调试入口会自动批准。真机验证：创建→计划审批→执行→验收
→交付物，日志出现 token 签发/结算，`done.txt = done by sujinn fixed tool`。

## 自动化验证（调试入口）

本机的 Android 17 拒绝 `adb shell input tap`（缺少 `INJECT_EVENTS`），所以
`MainActivity` 提供仅供调试的 intent extra：

```bash
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_hello true
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_hold true
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_engine true
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_task true
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_engine true \
  --ez autorun_task true --ez autorun_task_accept true
```

- `autorun_hello` 自动运行 `/bin/hello` 并写 `SujinnSmoke` logcat；
- `autorun_hold` 自动启动 `/bin/hold`，4 秒后调用停止流程。
- `autorun_engine` 在 `files/rootfs-ubuntu` 中通过 tawcroot 启动
  `/opt/sujinn/bin/sujinnd`（`--lead dsh`，127.0.0.1:8787），并写
  `SujinnSmoke` logcat；配合 `runtime/rootfs/verify-engine.sh` 做 R1-A
  回归。rootfs 的启动 wrapper 还会启动本地 mock 网关（127.0.0.1:8788）。
- `autorun_task` 在 engine 启动后自动运行任务面板中的示例任务（R1-B2 联调）。
- `autorun_task_accept` 在计划审批后自动批准，并在示例任务进入
  awaiting_review 后自动调用验收，用于无触摸注入环境的 UI 回归；两个 extra
  需和新启动的 Activity 一起传入。

这不是正式交互入口；正常产品路径仍应使用受控 UI 或明确授权的测试接口。

## 任务面板（0.5.4）

- “运行示例任务”：连接 engine（从 rootfs 的 `run/sujinnd.json` 读取端口和
  运行时 token），设置 `approval.policy=plan`，创建 `AndroidWorker-*` Bot 和
  文件任务；任务停在 draft，等待计划审批。
- “批准计划”：调用 `approvals.resolve` 批准 `task_plan`，之后轮询任务状态。
- “验收交付”：子任务进入 `awaiting_review` 后调用 `subtasks.accept`，完成后
  读取 `files/rootfs-ubuntu/var/lib/sujinn/workspace/done.txt` 显示交付物。
- 任务面板是开发期最小界面；尚无完整对话、拒绝/审批历史 UI、交付文件选择/导出。
- 当前 engine 的网关/令牌路径使用 rootfs 包装脚本；生产 App 必须把 token
  proxy、Keystore 和云端鉴权接入原生控制层。
- Manifest 声明 `INTERNET` 并设置 `usesCleartextTraffic="true"`，仅用于本地
  loopback engine；生产路径必须去掉宽泛明文策略并改用受控传输。

## Ubuntu rootfs 与 engine

当前 App 界面有“启动 engine / 停止 engine”按钮。Ubuntu 24.04 rootfs 目前
通过 adb 推入 App 私有目录，不是 APK 资产；rootfs 内置 git 供任务工作区
探测和工作树使用：

```bash
runtime/rootfs/build-ubuntu-rootfs.sh
adb install -r apps/android/app/build/outputs/apk/debug/app-debug.apk
runtime/rootfs/push-rootfs.sh
runtime/rootfs/verify-engine.sh
```

R1-A 门禁已于 2026-12-31 在 Xiaomi 15 / Android 17 上通过；`sujinnd` 启动后
`/api/health`、`/api/ready` 返回 200，界面显示 `engine 就绪`。R1-B1 也已通过：
rootfs 包含 Node/DSH、ACP profile 和本地 mock 网关，engine 选择 DSH lead，
经 `sujinn` CLI 聊天返回 `sujinn dev gateway mock reply`。详见
`docs/r1-engine-boot-gate.md` 和 `docs/r1-dsh-acp-gate.md`。当前 wrapper/dummy
gateway key 仅用于本地开发；固定工具/MCP 任务闭环与真实任务令牌尚未接入。

## tawcroot 与 guest 资产

- `app/src/main/jniLibs/arm64-v8a/libtawcroot.so`：从 tawc 固定提交
  `a49a4075228f4801dadc1eee584aed33fe8ea4ce` 的 tawcroot 源码编译；
  它是 ET_EXEC，却按 `.so` 命名以通过 Android jniLib 提取。许可证见
  `THIRD_PARTY_NOTICES.md` 与 `licenses/tawc-MIT.txt`。
- `app/src/main/assets/rootfs/bin/{hello,hold}`：仓库自有的 freestanding
  aarch64 guest 程序，不依赖 libc。
- 重新生成：
  ```bash
  runtime/tawcroot/build.sh
  runtime/guest-hello/build.sh
  ```
  前者需要 NDK 和网络拉取固定提交；产物已在本仓库，所以普通 APK 构建不需要
  重新运行它们。

## aarch64 环境注意事项

Google SDK 的 Linux `platform-tools/adb`、`build-tools/aapt2` 和新的 `android`
CLI 是 x86_64 二进制；在 aarch64 主机上直接运行会报 `Exec format error`。
Gradle 构建本身使用 AGP 从 Google Maven 解析的 `linux_arm64` aapt2，因此
`assembleDebug` 已通过。`sdkmanager` 通过
`com.android.sdklib.tool.sdkmanager.SdkManagerCli` 的 Java 入口工作（本机
`/usr/local/bin/sdkmanager` 包装脚本）。真机调试已安装 Ubuntu ARM64 `adb`
（`/usr/bin/adb`）；USB 在 proot 内不可用，需要无线调试。完整记录见
[docs/mobile-android-dev.md](../../docs/mobile-android-dev.md)。
