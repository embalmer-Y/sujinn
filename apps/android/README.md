# Sujinn Android App

这是 R1 的最小 Android 工程，目前只用于验证本机工具链并显示一行 `Sujinn R1`
文本；还没有 tawcroot、ACP/IPC、SAF、FGS、权限审批或真实任务界面。

## 构建

本机已验证的工具链：

- OpenJDK 17
- Gradle 9.9.4（wrapper 使用 `distributionSha256Sum` 校验）
- Android Gradle Plugin 9.5.3
- Android SDK Platform 37.2、Build-Tools 37.0.0
- Kotlin 2.2.10（AGP 9 内置 Kotlin）与 Compose BOM 2026.12.00
- `compileSdk=37.2`、`targetSdk=36`、`minSdk=29`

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
签名。用户已在真机手动安装并启动成功（2026-12-29）；尚未接入业务功能。

## aarch64 环境注意事项

Google SDK 的 Linux `platform-tools/adb`、`build-tools/aapt2` 和新的 `android`
CLI 是 x86_64 二进制；在 aarch64 主机上直接运行会报 `Exec format error`。
Gradle 构建本身使用 AGP 从 Google Maven 解析的 `linux_arm64` aapt2，因此
`assembleDebug` 已通过。`sdkmanager` 通过
`com.android.sdklib.tool.sdkmanager.SdkManagerCli` 的 Java 入口工作（本机
`/usr/local/bin/sdkmanager` 包装脚本）。真机调试需要另配 ARM64 `adb` 或使用
外部设备；不要把当前 SDK 里的 x86_64 `adb` 当作可用工具。
