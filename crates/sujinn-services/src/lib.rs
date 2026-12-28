//! sujinn 可选 CLI 服务管理。
//!
//! 设计边界（见 `docs/design-v2.md` §5.4）：
//! - 只接受已签名、未过期的审核目录；
//! - 官方源 + 固定 SHA-256 + 固定大小 + 版本锁定；
//! - 用户后下载，不随包分发；不镜像第三方代码；
//! - 只解包文件，不执行安装脚本；
//! - 每个服务独立 home/workspace/version 目录，安装后默认不启用；
//! - 模型通道允许 sujinn 网关或用户自有账号，由目录声明。

pub mod catalog;
pub mod manager;
pub mod release;

pub use catalog::{
    Artifact, ArtifactFormat, CATALOG_SCHEMA_VERSION, Capabilities, CatalogVerifier, LicenseInfo,
    ModelChannel, Review, ReviewStatus, RuntimeKind, ServiceCatalog, ServiceEntry, VerifiedCatalog,
};
pub use manager::{
    DownloadProgress, InstallOptions, InstalledService, LicenseAcceptance, ProgressCallback,
    ServiceManager, ServiceRecord, ServiceState,
};
pub use release::{GateCheck, ProductChannel, PublicReleaseGate};
