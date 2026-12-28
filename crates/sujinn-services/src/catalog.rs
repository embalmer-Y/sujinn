//! 可选 CLI 服务的签名目录。
//!
//! 目录由 sujinn 签名；App/引擎用公钥验签后才把目录内容交给
//! [crate::ServiceManager]。目录只含元数据（URL、校验和、许可证和权限），
//! 不含第三方代码本身。

use std::collections::HashSet;

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::Url;
use serde::{Deserialize, Serialize};

pub const CATALOG_SCHEMA_VERSION: u32 = 1;
pub const MAX_ARTIFACT_BYTES: u64 = 2 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceCatalog {
    pub schema_version: u32,
    pub key_id: String,
    pub issued_at: String,
    pub expires_at: String,
    pub services: Vec<ServiceEntry>,
}

impl ServiceCatalog {
    pub fn validate(&self) -> Result<()> {
        self.validate_at(Utc::now())
    }

    pub fn validate_at(&self, now: DateTime<Utc>) -> Result<()> {
        if self.schema_version != CATALOG_SCHEMA_VERSION {
            bail!("unsupported catalog schema version {}", self.schema_version);
        }
        if self.key_id.trim().is_empty() {
            bail!("catalog key_id must not be empty");
        }
        let issued = parse_time("issued_at", &self.issued_at)?;
        let expires = parse_time("expires_at", &self.expires_at)?;
        if expires <= now {
            bail!("service catalog expired at {}", self.expires_at);
        }
        if issued > expires {
            bail!("service catalog issued_at is after expires_at");
        }
        let mut seen = HashSet::new();
        for service in &self.services {
            service.validate()?;
            let key = (service.id.as_str(), service.version.as_str());
            if !seen.insert(key) {
                bail!(
                    "duplicate catalog service {} version {}",
                    service.id,
                    service.version
                );
            }
        }
        Ok(())
    }

    pub fn get(&self, id: &str, version: &str) -> Option<&ServiceEntry> {
        self.services
            .iter()
            .find(|service| service.id == id && service.version == version)
    }
}

fn parse_time(field: &str, value: &str) -> Result<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .with_context(|| format!("invalid catalog {field} timestamp {value:?}"))
        .map(|time| time.with_timezone(&Utc))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceEntry {
    pub id: String,
    pub display_name: String,
    pub vendor: String,
    pub description: String,
    pub version: String,
    /// 例如 `linux-aarch64`。
    pub platform: String,
    pub artifact: Artifact,
    pub license: LicenseInfo,
    pub terms_url: String,
    pub source_page: String,
    pub model_channels: Vec<ModelChannel>,
    pub capabilities: Capabilities,
    pub review: Review,
    /// 是否已通过服务级公开分发审核；默认 false，只用于内测。
    #[serde(default)]
    pub public_eligible: bool,
}

impl ServiceEntry {
    pub fn validate(&self) -> Result<()> {
        if !safe_id(&self.id) {
            bail!("invalid service id {:?}", self.id);
        }
        if self.display_name.trim().is_empty() || self.vendor.trim().is_empty() {
            bail!("service {} has empty display_name/vendor", self.id);
        }
        if self.version.trim().is_empty() || !safe_version(&self.version) {
            bail!("service {} has invalid version {:?}", self.id, self.version);
        }
        if self.platform.trim().is_empty() {
            bail!("service {} has empty platform", self.id);
        }
        self.artifact.validate()?;
        self.license.validate()?;
        validate_url("terms_url", &self.terms_url)?;
        validate_url("source_page", &self.source_page)?;
        if self.model_channels.is_empty() {
            bail!("service {} has no model channels", self.id);
        }
        let mut channels = HashSet::new();
        for channel in &self.model_channels {
            if !channels.insert(channel) {
                bail!(
                    "service {} has duplicate model channel {:?}",
                    self.id,
                    channel
                );
            }
        }
        self.review.validate(&self.id)?;
        Ok(())
    }

    /// 目录中可以存在未通过审核/不可安装的条目；安装前必须检查。
    pub fn ensure_installable_for(&self, platform: &str) -> Result<()> {
        if self.review.status != ReviewStatus::Approved {
            bail!(
                "service {} {} is not approved for installation",
                self.id,
                self.version
            );
        }
        if self.platform != platform {
            bail!(
                "service {} is for {}, this runtime is {}",
                self.id,
                self.platform,
                platform
            );
        }
        if !self.capabilities.acp || !self.capabilities.tool_approval {
            bail!(
                "service {} must support ACP and tool approval before it can be installed",
                self.id
            );
        }
        self.artifact.ensure_supported()
    }

    pub fn supports_channel(&self, channel: ModelChannel) -> bool {
        self.model_channels.contains(&channel)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub url: String,
    /// 小写 hex 的 SHA-256。
    pub sha256: String,
    pub bytes: u64,
    pub format: ArtifactFormat,
    pub entrypoint: String,
    pub runtime: RuntimeKind,
}

impl Artifact {
    fn validate(&self) -> Result<()> {
        validate_url("artifact.url", &self.url)?;
        let digest = hex::decode(&self.sha256).context("artifact.sha256 is not hex")?;
        if digest.len() != 32 {
            bail!("artifact.sha256 must be a 32-byte SHA-256 digest");
        }
        if self.bytes == 0 || self.bytes > MAX_ARTIFACT_BYTES {
            bail!(
                "artifact bytes {} is outside (0, {}]",
                self.bytes,
                MAX_ARTIFACT_BYTES
            );
        }
        validate_relative_path("artifact.entrypoint", &self.entrypoint)?;
        self.ensure_supported()
    }

    fn ensure_supported(&self) -> Result<()> {
        match self.format {
            ArtifactFormat::TarGz => {}
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArtifactFormat {
    #[serde(rename = "tar.gz")]
    TarGz,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeKind {
    Native,
    Node,
    Python,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseInfo {
    pub name: String,
    pub url: String,
}

impl LicenseInfo {
    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            bail!("license.name must not be empty");
        }
        validate_url("license.url", &self.url)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelChannel {
    /// sujinn 云网关 + 任务令牌。
    Gateway,
    /// 用户自己的厂商账号/API Key；高级模式，外部计费。
    OwnAccount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    #[serde(default)]
    pub acp: bool,
    #[serde(default)]
    pub tool_approval: bool,
    #[serde(default)]
    pub memory_injection: bool,
    #[serde(default)]
    pub cancel: bool,
    #[serde(default)]
    pub artifacts: bool,
    #[serde(default)]
    pub usage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub status: ReviewStatus,
    pub reviewed_at: String,
    pub reviewer: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

impl Review {
    fn validate(&self, service_id: &str) -> Result<()> {
        parse_time("review.reviewed_at", &self.reviewed_at)
            .with_context(|| format!("service {service_id} has invalid review timestamp"))?;
        if self.status == ReviewStatus::Approved && self.reviewer.trim().is_empty() {
            bail!("service {service_id} is approved but has no reviewer");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewStatus {
    Pending,
    Approved,
    Rejected,
}

fn safe_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.as_bytes()[value.len() - 1].is_ascii_alphanumeric()
}

fn safe_version(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value != "."
        && value != ".."
        && !value.contains('/')
        && !value.contains('\\')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'+' | b'-'))
}

fn validate_url(field: &str, value: &str) -> Result<()> {
    let url = Url::parse(value).with_context(|| format!("{field} is not a valid URL"))?;
    if !matches!(url.scheme(), "https" | "http") {
        bail!("{field} must use http(s)");
    }
    Ok(())
}

fn validate_relative_path(field: &str, value: &str) -> Result<()> {
    if value.trim().is_empty() {
        bail!("{field} must not be empty");
    }
    let path = std::path::Path::new(value);
    if path.is_absolute() {
        bail!("{field} must be a relative path");
    }
    for component in path.components() {
        match component {
            std::path::Component::Normal(_) => {}
            _ => bail!("{field} contains a non-normal path component"),
        }
    }
    Ok(())
}

/// 已通过签名和有效期校验的目录。只有 [CatalogVerifier] 能构造它。
#[derive(Debug, Clone)]
pub struct VerifiedCatalog {
    catalog: ServiceCatalog,
}

impl VerifiedCatalog {
    pub fn catalog(&self) -> &ServiceCatalog {
        &self.catalog
    }

    pub fn get(&self, id: &str, version: &str) -> Option<&ServiceEntry> {
        self.catalog.get(id, version)
    }
}

/// Ed25519 目录验签器。`key_id` 必须与目录中的 `key_id` 一致。
#[derive(Clone)]
pub struct CatalogVerifier {
    key_id: String,
    key: VerifyingKey,
}

impl CatalogVerifier {
    pub fn new(key_id: impl Into<String>, public_key_hex: &str) -> Result<Self> {
        let key_bytes = hex::decode(public_key_hex).context("public key is not hex")?;
        let key_bytes: [u8; 32] = key_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("public key must be 32 bytes"))?;
        let key = VerifyingKey::from_bytes(&key_bytes).context("invalid Ed25519 public key")?;
        Ok(Self {
            key_id: key_id.into(),
            key,
        })
    }

    pub fn key_id(&self) -> &str {
        &self.key_id
    }

    pub fn verify(&self, catalog_bytes: &[u8], signature_hex: &str) -> Result<VerifiedCatalog> {
        self.verify_at(catalog_bytes, signature_hex, Utc::now())
    }

    pub fn verify_at(
        &self,
        catalog_bytes: &[u8],
        signature_hex: &str,
        now: DateTime<Utc>,
    ) -> Result<VerifiedCatalog> {
        let signature_bytes = hex::decode(signature_hex).context("signature is not hex")?;
        let signature_bytes: [u8; 64] = signature_bytes
            .try_into()
            .map_err(|_| anyhow::anyhow!("signature must be 64 bytes"))?;
        let signature = Signature::from_bytes(&signature_bytes);
        self.key
            .verify_strict(catalog_bytes, &signature)
            .context("catalog signature verification failed")?;
        let catalog: ServiceCatalog =
            serde_json::from_slice(catalog_bytes).context("parse signed service catalog")?;
        if catalog.key_id != self.key_id {
            bail!(
                "catalog key_id {:?} does not match verifier key {:?}",
                catalog.key_id,
                self.key_id
            );
        }
        catalog.validate_at(now)?;
        Ok(VerifiedCatalog { catalog })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[7u8; 32])
    }

    fn entry() -> ServiceEntry {
        ServiceEntry {
            id: "demo-cli".into(),
            display_name: "Demo CLI".into(),
            vendor: "Example".into(),
            description: "test service".into(),
            version: "1.2.3".into(),
            platform: "linux-aarch64".into(),
            artifact: Artifact {
                url: "https://example.com/demo-1.2.3.tar.gz".into(),
                sha256: "00".repeat(32),
                bytes: 100,
                format: ArtifactFormat::TarGz,
                entrypoint: "bin/demo".into(),
                runtime: RuntimeKind::Native,
            },
            license: LicenseInfo {
                name: "MIT".into(),
                url: "https://example.com/LICENSE".into(),
            },
            terms_url: "https://example.com/terms".into(),
            source_page: "https://example.com/source".into(),
            model_channels: vec![ModelChannel::Gateway, ModelChannel::OwnAccount],
            capabilities: Capabilities {
                acp: true,
                tool_approval: true,
                memory_injection: false,
                cancel: true,
                artifacts: true,
                usage: true,
            },
            review: Review {
                status: ReviewStatus::Approved,
                reviewed_at: "2026-12-01T00:00:00Z".into(),
                reviewer: "sujinn".into(),
                notes: None,
            },
            public_eligible: false,
        }
    }

    fn catalog() -> ServiceCatalog {
        ServiceCatalog {
            schema_version: CATALOG_SCHEMA_VERSION,
            key_id: "test-catalog-key".into(),
            issued_at: "2026-12-01T00:00:00Z".into(),
            expires_at: "2027-12-01T00:00:00Z".into(),
            services: vec![entry()],
        }
    }

    fn signed(catalog: &ServiceCatalog) -> (Vec<u8>, String) {
        let bytes = serde_json::to_vec(catalog).unwrap();
        let signature = signing_key().sign(&bytes);
        (bytes, hex::encode(signature.to_bytes()))
    }

    #[test]
    fn catalog_signature_and_expiry_are_verified() {
        let catalog = catalog();
        catalog.validate().unwrap();
        let (bytes, signature) = signed(&catalog);
        let public = hex::encode(signing_key().verifying_key().to_bytes());
        let verifier = CatalogVerifier::new("test-catalog-key", &public).unwrap();
        verifier.verify(&bytes, &signature).unwrap();

        let mut tampered = bytes.clone();
        tampered.push(b' ');
        assert!(verifier.verify(&tampered, &signature).is_err());

        let wrong_key = CatalogVerifier::new("wrong-key", &public).unwrap();
        assert!(wrong_key.verify(&bytes, &signature).is_err());
    }

    #[test]
    fn expired_or_unapproved_services_are_not_installable() {
        let mut catalog = catalog();
        catalog.expires_at = "2026-01-01T00:00:00Z".into();
        let (bytes, signature) = signed(&catalog);
        let public = hex::encode(signing_key().verifying_key().to_bytes());
        let verifier = CatalogVerifier::new("test-catalog-key", &public).unwrap();
        assert!(verifier.verify(&bytes, &signature).is_err());

        let mut pending = entry();
        pending.review.status = ReviewStatus::Pending;
        assert!(pending.ensure_installable_for("linux-aarch64").is_err());
        let mut no_acp = entry();
        no_acp.capabilities.acp = false;
        assert!(no_acp.ensure_installable_for("linux-aarch64").is_err());
    }

    #[test]
    fn unsafe_ids_and_paths_are_rejected() {
        let mut bad = entry();
        bad.id = "../escape".into();
        assert!(bad.validate().is_err());
        let mut bad = entry();
        bad.artifact.entrypoint = "../bin/demo".into();
        assert!(bad.validate().is_err());
        let mut bad = entry();
        bad.artifact.sha256 = "not-hex".into();
        assert!(bad.validate().is_err());
    }
}
