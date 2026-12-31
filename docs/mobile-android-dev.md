# 手机内 Android 开发记录（2026-12-30，2026-12-31 更新）

> 这是 Sujinn 自己的 dogfooding 记录：在手机上构建、安装、调试 Android 应用的
> 经验，用来准备未来“用户手机内编译调试 App”的能力。当前环境是 **DSH Go 的
> Ubuntu 24.04 proot**，不是 Sujinn 自己的 guest；下面很多结论最终要在
> Sujinn 的 guest 里重新验证。

## 结论

- 手机上可以完成 APK 构建、无线安装、logcat、UIAutomator dump 和运行 tawcroot
  guest；工具链已验证到 `assembleDebug`。
- 自动安装/跨 App 调试已通过无线 adb 打通，但需要用户开启无线调试；该机
  `adb shell input tap` 被系统拒绝，UI 交互需 App 测试入口、instrumentation
  或手机操控。
- 已能在真机上通过 tawcroot 启动 Ubuntu 24.04 rootfs 和 `sujinnd` 引擎，
  R1-A engine boot 门禁通过（2026-12-31）。
- R1-B1 已通过：engine 选择 DSH 0.3.0-rc.2，DSH ACP 经本地 mock 网关完成
  一轮聊天（无付费模型调用）。
- R1-B2 真机通过：Worker 只能通过固定工具写文件；网关强制任务令牌，
  engine 签发/结算/撤销任务令牌并在预算耗尽时暂停任务；App 0.5.4 任务面板
  在真机自动创建/验收任务并显示交付物。rootfs 补 git，App 补 `INTERNET`
  权限以连接本机 engine。
- 当前手机内工具链的关键事实：
  - SDK 的 Linux ARM64 官方 NDK 目前只有 `ndk;31.0.16996043`（r31-beta1）；
    NDK 28.2 等稳定版只提供 x86_64 Linux 主机包。
  - tawcroot 源码是 MIT；整个 TAWC APK 是 GPL-3.0 是因为它打包了
    `termux-extrakeys`。我们只编译 tawcroot 源码，不带这些组件。
  - 官方 SDK 的 `adb`、build-tools 原生 `aapt2`、新的 `android` CLI 是 x86_64；
    AGP 会从 Google Maven 解析 `linux_arm64` aapt2，Ubuntu 的 ARM64 `adb` 可
    运行并启动服务。

## 当前环境（2026-12-30）

- 设备：Xiaomi 15（型号 `24129PN74C`），Android 17；内核
  `6.6.118-android15-8-...`，aarch64；Ubuntu 24.04 proot（DSH Go 内）。
- 资源：根分区 479G，可用约 177–188G；内存 14GiB，可用约 3.6–5.6GiB；swap
  15GiB。
- JDK：OpenJDK 17.0.21.1（headless，aarch64）。
- Gradle：9.9.4，wrapper 固定并校验 SHA-256（发行包当前走腾讯镜像）。
- Android Gradle Plugin：9.5.3；Kotlin：2.2.10（AGP 9 内置）；Compose BOM
  `2026.12.00`。
- Android SDK：`/opt/android-sdk`，已装 cmdline-tools 24.0、platform-tools
  37.0.3、platforms android-36/37.2、build-tools 36.0.0/37.0.0；全部 SDK
  许可证已接受（`/opt/android-sdk/licenses`）。
- Android 应用：`compileSdk=37.2`、`targetSdk=36`、`minSdk=29`。
- NDK：31.0.16996043（r31-beta1），`/opt/android-sdk/ndk/31.0.16996043`。
- adb：Ubuntu apt 的 ARM64 `adb 34.0.4-debian`（`/usr/bin/adb`）；2026-12-31
  已通过无线调试配对并连接，`adb devices` 显示 Xiaomi 15。

实测占用：

| 项目 | 占用 |
|---|---:|
| SDK 总计（含 NDK） | 约 2.9 GiB |
| NDK 31 | 约 2.1 GiB |
| platform-tools + build-tools + platforms + cmdline-tools | 约 0.8 GiB |
| Gradle cache | 约 0.95 GiB |
| tawc 源码缓存（固定提交） | 约 4.6 MiB |
| 当前 debug APK | 约 32 MiB |

## 已打通的流程

```bash
cd apps/android
ANDROID_HOME=/opt/android-sdk ./gradlew --no-daemon :app:assembleDebug
```

- 首次 wrapper 下载约 1 分 46 秒；首次最小 Kotlin APK 约 51 秒；Compose
  构建约 25 秒；增量构建约 14 秒（本机实测，取决于负载）。
- 生成 `apps/android/app/build/outputs/apk/debug/app-debug.apk`；包名
  `com.sujinn.app`，v2 debug 签名。
- 用户已手动安装并启动最初的纯 Compose smoke APK。
- 2026-12-31：无线调试配对/连接成功；`adb install -r`、`adb logcat`、
  `adb shell am start`、`uiautomator dump` 均可用。
- 同一台设备上 `adb shell input tap` 被系统拒绝（`INJECT_EVENTS`）；
  自动化验证改用 App 的调试 intent extra（见下文“自动化验证”）。

## aarch64 关键坑

1. **SDK 命令行与原生工具**：`cmdline-tools/latest/bin/android`、官方
   `platform-tools/adb`、`build-tools/*/aapt2` 是 x86_64；直接执行会
   `Exec format error`。`sdkmanager` 是 shell 包装，最终也会调用 x86_64 CLI，
   本机改用 Java 入口：
   ```bash
   java -cp '/opt/android-sdk/cmdline-tools/latest/lib/*' \
     com.android.sdklib.tool.sdkmanager.SdkManagerCli --sdk_root=/opt/android-sdk ...
   ```
   （已包装成 `/usr/local/bin/sdkmanager`）。
2. **aapt2**：Gradle 中 AGP 会从 Google Maven 拉取
   `aapt2-9.5.3-16666295-linux_arm64.jar` 并使用其中的 aapt2，因此 APK 构建
   不依赖 SDK build-tools 里的 x86_64 aapt2。
3. **adb**：安装 Ubuntu 的 `adb` 包即可在 aarch64 上运行；但 proot 里没有
   USB 设备访问，只能走无线调试。见下文。
4. **NDK**：官方 Linux ARM64 包只有 NDK 31（r31-beta1）；其主机工具链目录是
   `toolchains/llvm/prebuilt/linux-arm64`。上游 `tawcroot/build.sh` 把路径
   写死为 `linux-x86_64`，所以 `runtime/tawcroot/build.sh` 用一个
   `ndk-bridge/toolchains/llvm/prebuilt/linux-x86_64` 符号链接桥接，不改上游
   脚本。
5. **解压保真**：用 Python `zipfile` 解 NDK 会丢可执行位和符号链接，导致
   `clang-23: command not found`。正式工具链 provisioning 必须保留 Unix 权限/
   符号链接，或解压后统一恢复；本机已按 zip 元数据恢复。
6. **主机测试限制**：`make -C tawcroot tawcroot` 的上游 Makefile 只支持
   x86_64 主机，aarch64 主机会编译 x86_64 汇编 stub 而失败；Android 交叉编译
   路径不受影响。

## 许可证事实更正

- `tawc` 项目自己的源码是 **MIT**；整个 TAWC APK 是 **GPL-3.0-only**，原因
  是它打包了 `termux-extrakeys`（引用 GPLv3 的 `termux-shared`）。
- 我们只使用 `tawcroot/` 源码并在 APK 里分发 `libtawcroot.so`；不编译
  `termux-extrakeys`、不打包 TAWC 的完整 APK。tawcroot 相关 MIT 许可文本在
  `licenses/tawc-MIT.txt`，APK 内放在
  `assets/tawcroot-MIT.txt`。
- Sujinn 仓库采用 AGPL-3.0-only；tawcroot 的 MIT 与此相容。
- 这降低了之前“tawc 是 GPL-3.0、闭源不可用”的担忧；上线前仍建议律师确认
  整体分发方案（尤其是 PRoot 等其他组件）。

## 当前 tawcroot smoke

- 上游固定提交：`a49a4075228f4801dadc1eee584aed33fe8ea4ce`。
- `runtime/tawcroot/build.sh` 会拉取固定提交的 `tawcroot/` 与 `scripts/`，
  用 NDK ARM64 编译，产物为
  `apps/android/app/src/main/jniLibs/arm64-v8a/libtawcroot.so`。
- 当前产物：118,416 字节，aarch64，ELF `ET_EXEC`，无 `PT_INTERP`，固定入口
  基址 `0x2000000000`，按 16KB 页对齐构建。文件名仍是 `.so`，这是 Android
  jniLibs 提取规则的需要；实际是可直接执行的非 PIE 程序。
- App 打包：`packaging.jniLibs.useLegacyPackaging = true`，
  `keepDebugSymbols += "**/libtawcroot.so"`；合并后的 manifest 会显示
  `android:extractNativeLibs="true"`，所以运行时可从
  `applicationInfo.nativeLibraryDir` 取得真实文件。
- `GuestSmoke.kt` 从 assets 复制两个极小的静态 guest 程序到
  `filesDir/rootfs/bin/`，然后启动：
  ```text
  <nativeLibraryDir>/libtawcroot.so -r <filesDir>/rootfs -- /bin/hello
  ```
  `hello` 写一行输出并退出；`hold` 循环 sleep，用来测试停止。
- guest 二进制是我们自己的 freestanding aarch64 ELF，不依赖 libc；只在
  `tawcroot` 内运行，不代表已经验证了 Ubuntu/glibc/engine。
- 当前 smoke APK 已构建成功（32MB，含 tawcroot/guest 资产）；用户已安装并
  报告 App 正常工作（2026-12-30）。2026-12-31 通过无线 adb 安装当前
  `0.2.3`（versionCode 5）并自动验证：hello 输出
  `guest boot ok: tawcroot works` 且 `exit=0`；hold 启动后可停止，退出码
  143，App 显示“guest 已退出”。下一步继续 Ubuntu rootfs/engine。

## 自动化验证（2026-12-31）

`adb shell input tap` 在这台 Android 17 设备上返回
`SecurityException: Injecting input events requires ... INJECT_EVENTS`，所以
不能用 adb 点击 App 按钮。我们在 `MainActivity` 加了仅供调试的 intent extra：

```bash
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_hello true
adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_hold true
```

- `autorun_hello`：启动后自动运行 `/bin/hello`；日志 tag `SujinnSmoke`。
- `autorun_hold`：自动启动 `/bin/hold`，4 秒后调用停止流程。
- 验证命令：
  ```bash
  adb logcat -c
  adb shell am start -n com.sujinn.app/.MainActivity --ez autorun_hello true
  adb logcat -d -s SujinnSmoke:I '*:S'
  adb shell uiautomator dump /sdcard/window.xml
  ```
- 修复了停止常驻 guest 时 `InterruptedIOException` 被误报为“启动失败”的问题；
  现在停止会正常显示 `guest 已退出` 和退出码。
- 上述 intent extra 只用于开发/自动化验证；正式交互仍应使用 UI 或受控测试
  入口，不能让模型通过任意 extra 执行任务。

## Ubuntu rootfs + engine + DSH（2026-12-31）

- 使用 Ubuntu 24.04.5 base arm64 rootfs；R1-A 时约 43MB tar/142MB 解包，
  R1-B1 加入 Node 24.22.3、DSH 0.3.0-rc.2、本地 mock 网关与 ACP profile 后
  约 261MB tar/859MB 解包（含 `sujinn-mcp`）；
  rootfs 放在 App 私有目录 `files/rootfs-ubuntu`。
- `runtime/rootfs/build-ubuntu-rootfs.sh` 生成 rootfs（固定 SHA-256、放入
  release `sujinnd`/`sujinn-mcp`/`sujinn-gateway`、CA 证书、DSH profile），
  `push-rootfs.sh` 通过 `adb push` 到
  `/data/local/tmp` 后用 `run-as` + toybox tar 解包到 App 私有目录。
  **这是开发期 provisioning，不是产品路径**；rootfs 尚未打进 APK 或做签名更新。
- `GuestSmoke.startEngine` 以 `libtawcroot.so -r rootfs-ubuntu` 启动 guest，
  绑定 `/dev`、`/proc`、`/sys`，用 `/usr/bin/env -i` 清环境后执行：
  `sujinnd --home /var/lib/sujinn serve --lead dsh --bind 127.0.0.1 --port 8787`。
- rootfs 的 `start-sujinnd.sh`（开发期 wrapper，安装为 `/opt/sujinn/bin/sujinnd`）
  启动本地 `sujinn-gateway`（127.0.0.1:8788，mock，无 upstream）、写入 dummy
  `SUJINN_GATEWAY_KEY`，设置 DSH provider 环境变量后 exec `sujinnd.real`。
  engine 支持环境变量，将 `sujinn-gateway` provider 注入 DSH patch。
- 实测：`sujinnd_ready` JSON 输出；`/var/lib/sujinn/run/sujinnd.json` 写入；
  `/api/health` 200、`/api/ready` 200；App 状态“engine 就绪”；进程列表可见
  `sujinnd.real` 与 `sujinn-gateway`。`runtime/rootfs/verify-engine.sh` 输出
  `R1-A engine boot gate: PASS`。完整门禁见
  [r1-engine-boot-gate.md](r1-engine-boot-gate.md)。
- R1-B1：engine 日志确认 `configured a DSH provider from environment` 与
  `lead backend: dsh version=Some("0.3.0-rc.2")`；经 `adb forward` 用
  `sujinn` CLI 发送聊天，DSH ACP 经本地 mock 网关返回
  `sujinn dev gateway mock reply`，`sujinn-mcp` 被启动，无真实模型调用。
  详见 [r1-dsh-acp-gate.md](r1-dsh-acp-gate.md)。
- 本轮遇到的坑：
  1. Ubuntu base 没有 CA 证书，`reqwest Client::new` 直接 panic
     (`No CA certificates were loaded from the system`)；补
     `/etc/ssl/certs/ca-certificates.crt` 后通过。
  2. App 数据目录不能创建硬链接（`run-as` 下 `ln` 被拒）；rootfs tar 用
     `--hard-dereference` 存为副本，符号链接保留，解包无错误。
  3. DSH 是 Node 应用，需要完整复制 `/opt/node` 和 `/opt/dsh`（约 690MB）；
     DSH ACP profile 从宿主 `/root/.dsh/profiles/acp` 复制（不含 credentials）。
  4. 当前 wrapper 和 dummy gateway key 仅用于本地 mock 验证；产品必须使用
     真实模型网关/任务令牌，长期密钥不入 guest。

## 无线调试（2026-12-31 已打通）

Ubuntu ARM64 adb 已装并启动 server。要自动化安装、logcat 和截图：

1. 在手机上进入 设置 → 关于手机，连续点“版本号”开启开发者选项。
2. 进入 开发者选项 → 无线调试，打开；点“使用配对码配对设备”，记下配对码和
   “IP 地址和端口”。连接时用的是无线调试页面上的“IP 地址和端口”，通常和
   配对端口不同。
3. 在本环境执行：
   ```bash
   adb pair <IP>:<配对端口>
   # 输入配对码
   adb connect <IP>:<连接端口>
   adb devices
   ```
   也可以先试 `adb mdns services` 看能否发现 `_adb-tls-connect._tcp`。
4. 配对成功后，可验证 `adb install -r app-debug.apk`、`adb logcat`、
   `adb exec-out screencap -p`。

系统不允许普通 App 静默启用无线调试或静默安装；这必须是用户主动开启的
“开发模式”。如果配对在 proot 内失败，回退到手动安装 APK，并在 App 内做日志
导出。

首次尝试（2026-12-30）失败：`adb pair` 返回
`Unable to start pairing client`，从本环境探测配对端口为
`Connection refused`。原因是切到 DSH 聊天后配对窗口关闭/配对端口过期。
2026-12-31 第二次成功：用户先发“开始”，随后保持配对窗口打开；助手通过
手机操控读屏取得当次配对码和端口，立即执行 `adb pair`，再读无线调试主页的
连接端口并执行 `adb connect`。配对码/端口是当次动态信息，不应写入仓库或
公开聊天。

在系统设置页，DSH 手机操控只能读屏，不能点击或输入（会被“安全服务”拦截）；
用户必须自己进入配对窗口。未来若要让 Sujinn 全自动做这件事，需要系统级
辅助能力或 app 自身可用的入口，不能假设 adb 能注入输入事件。

后续连接经验（2026-12-31）：

- 无线调试连接端口会变化；ADB 断开后需用户从无线调试主页提供当前
  `IP:端口`；本机 proot 的 `adb mdns services` 为空，不能自动发现。
- MIUI 的 `adb install` 可能要求手机确认并报
  `INSTALL_FAILED_USER_RESTRICTED: Install canceled by user`；用户手动安装
  APK 或开启“USB安装/USB调试（安全设置）”后再确认。
- 卸载 App 会一并删除 `files/rootfs-ubuntu`；保留下载目录的 rootfs tar。

## 对未来 Sujinn“手机内编译调试”的输入

1. **工具链 provisioning**：需要版本清单、SHA-256、许可证接受、磁盘/内存
   检查、按主机架构选择 JDK/SDK/NDK/Gradle/aapt2；不能假设 Linux 主机是
   x86_64。当前 SDK 原生工具和稳定 NDK 的 ARM64 缺口要在产品层解决（候选：
   等待稳定 ARM64 NDK、提供自带 sysroot 的构建服务、或使用外部构建机）。
2. **构建服务**：Gradle heap、超时、日志、缓存、FGS 保活、温升/电量；APK
   构建成功不等于任务成功，还要有可回退的失败日志和产物校验。
3. **调试服务**：无线 adb 是当前现实可用的跨 App logcat/安装通道；产品必须
   明确“需要用户开启无线调试”，不能承诺完全无感。至少要验证
   `adb install -r`、`adb shell am start`、`adb logcat`、截图，并且每次安装
   有用户确认或授权记录。该设备上 `adb shell input tap` 被 `INJECT_EVENTS`
   拦截，UI 自动化要准备 App 测试入口、instrumentation 或手机操控方案。
4. **安全边界**：开发能力是任意代码执行/网络/安装，应作为可选服务槽或独立
   workspace，默认关闭，按任务授权；不能让默认固定工具路径或 Sujinn 长期
   密钥暴露在 guest 中。
5. **许可证/再分发**：JDK/SDK/Gradle/NDK 不直接随 APK 分发；由用户在现场
   接受 SDK 许可再从官方源下载、校验。tawcroot 的 MIT 文本要随二进制保留。
6. **数据与基准**：把“在手机内从零准备工具链→构建→安装→启动→看日志”记为
   可重复基准，记录耗时、磁盘、内存、失败点。

## 下一步

1. R1-A engine boot 和 R1-B1 DSH ACP + mock 网关已通过；下一阶段是 Worker
   固定工具/MCP 任务闭环（一个文件任务）、任务令牌预算和 App 侧任务 UI。
2. 把无线 adb 安装/logcat 用于后续每轮真机验证；保持手动安装和 App 内日志
   导出作为降级。rootfs 之后要做成可验证的 APK/签名包，并加入 FGS/Keystore。
3. 在 Sujinn 自己的 guest 里重做工具链 provisioning 和构建闭环，作为后续
   “App 开发”可选服务的技术验证；当前阶段不把它产品化。
