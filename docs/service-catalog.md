# 可选 CLI 服务目录与 Service Manager

状态（2026-12-28）：**R2 内测基础设施的第一个 crate**，`crates/sujinn-services`
已实现，但还没有接入 Android App、没有真实目录签名密钥和经过审核的服务条目。
服务线默认关闭，本轮没有把任何第三方 CLI 放入仓库。

## 范围

design-v2 §5.4 的关键约束：

- App 内点击下载，入口只在“设置 → 高级 → CLI 服务”；不开放终端、任意 URL 或本地包安装。
- 云端只下发签名元数据；sujinn 不镜像、不代理第三方二进制。
- 固定版本、SHA-256、固定大小；禁止 postinstall/安装脚本。
- 每服务独立服务槽（home/workspace/version），默认停用，可一键卸载并清理数据。
- 安装前展示并接受厂商许可证与 ToS；sujinn 不代替用户同意。
- 两条模型通道：sujinn 云网关任务令牌，或用户自有账号（高级模式，外部计费）。

## 已实现

`sujinn-services` 提供两层 API：

1. **`CatalogVerifier` / `ServiceCatalog`**
   - Ed25519 验签；目录带 `key_id`、`issued_at`、`expires_at`；
   - 固定版本的服务条目，包含官方源 URL、SHA-256、大小、解包格式、入口点、
     许可证链接、Terms 链接、模型通道、能力（必须声明 `acp` 和 `tool_approval`）
     和审核状态；
   - 只允许 `review.status=approved`、平台匹配、通过 ACP 能力检查的条目安装。

2. **`ServiceManager`**
   - `install()` 接收**已验签**的 `VerifiedCatalog`，不接收任意 URL；
   - 下载仅允许 HTTPS（测试专用 loopback HTTP），不跟随重定向、不走代理；
   - 校验服务端 `Content-Length`（若给出）、下载过程逐块 SHA-256、最终大小；
   - 只解包 `.tar.gz` 中的普通文件和目录；拒绝符号链接、硬链接、设备文件、
     绝对路径和 `..` 路径；
   - 不运行任何安装脚本；解包到临时 staging，校验入口文件后原子改名进版本槽；
   - 每个服务有 `home/`、`workspace/`、`versions/<version>/`；
   - `state.json` 记录版本、许可证接受时间、模型通道、启用状态；安装后默认停用；
   - `set_enabled()` 只切开关；`remove_service()` 删除该服务所有版本和 home/workspace。
   - 服务根目录和状态文件使用 `0700`/`0600` 权限。

## 目录示例（仅结构，不是真实服务）

```json
{
  "schema_version": 1,
  "key_id": "sujinn-catalog-2026-01",
  "issued_at": "2026-12-28T00:00:00Z",
  "expires_at": "2027-03-28T00:00:00Z",
  "services": [
    {
      "id": "example-cli",
      "display_name": "Example CLI",
      "vendor": "Example Vendor",
      "description": "示例条目，不可安装",
      "version": "1.2.3",
      "platform": "linux-aarch64",
      "artifact": {
        "url": "https://example.com/releases/example-cli-1.2.3-linux-arm64.tar.gz",
        "sha256": "<64 hex>",
        "bytes": 12345678,
        "format": "tar.gz",
        "entrypoint": "bin/example-cli",
        "runtime": "node"
      },
      "license": {"name": "Apache-2.0", "url": "https://example.com/LICENSE"},
      "terms_url": "https://example.com/terms",
      "source_page": "https://example.com/source",
      "model_channels": ["gateway", "own_account"],
      "capabilities": {
        "acp": true,
        "tool_approval": true,
        "memory_injection": false,
        "cancel": true,
        "artifacts": true,
        "usage": true
      },
      "review": {
        "status": "approved",
        "reviewed_at": "2026-12-01T00:00:00Z",
        "reviewer": "sujinn"
      },
      "public_eligible": false
    }
  ]
}
```

云端用私钥对目录 JSON 的原始字节签名；App 用固定公钥和 `key_id` 验签后才
构造 `VerifiedCatalog`。私钥不进入仓库，也不下发给 App。

## 尚未完成 / 进入公开版前的门禁

### 产品通道与公开版门禁

- `ProductChannel::InternalBeta` 是默认值；R2 内测可直接安装审核目录中的条目。
- `ProductChannel::Public` 下，安装和启用服务前必须提供 `PublicReleaseGate`，
  且三项都通过并有证据编号、评审时间：
  - `strong_isolation`：强隔离方案评审；
  - `license_terms`：许可证 / ToS 审核；
  - `store_policy`：应用商店动态下载政策预审。
- 服务条目还必须标记 `public_eligible: true`；默认 false，避免公开版误装只在内测
  验证过的服务。
- 门禁不满足时，`install` / `set_enabled` 在下载或启用前直接拒绝。

### 下载进度与取消

- `ServiceManager::install_with_options(..., InstallOptions)` 支持：
  - `with_progress(callback)`：下载开始、每 256 KiB、以及结束时回调
    `DownloadProgress { received, total }`；
  - `with_cancel_token(token)`：在下载循环中检查取消；取消后清理临时文件，
    未完成版本不会进入服务槽或 state。
- `ServiceManager::install` 是默认无进度的便捷入口。
- 这些只是 core 层能力，App 的下载进度条、取消按钮和错误文案仍需接入。

### 仍待完成

- App 的 CLI 服务页：列表、许可证展示、下载进度、取消、启用/停用、卸载 UI
  （core 已支持进度/取消）。
- 真实目录签名密钥、密钥轮换、目录 CDN 和离线缓存策略。
- 第三方服务的 ACP 适配器、按任务启停、资源上限和受控出口。
- 服务槽与 sujinn DB/Keystore/登录态/整块 `/sdcard` 隔离的 App/内核侧实现；
  当前 ServiceManager 只提供路径布局，**路径隔离不是安全边界**。
- 强隔离达标方案（专用服务 rootfs、独立 UID/AVF 等）——R4 公开版门禁。
- Qwen Code 的许可证/ToS、下载源、模型通道和 ACP 审批逐项审核；
  WorkBuddy Code 许可证口径未确认前不进目录。
- 商店对动态下载并执行第三方代码的政策预审。

这些门禁通过前，服务线只能作为 R2 内测基础设施，不应在消费版暴露。
