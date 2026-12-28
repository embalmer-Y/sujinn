//! 服务槽：官方源下载、完整性校验、安全解包和本地记录。
//!
//! 这里不执行第三方代码，也不设置 DSH/系统工具。卸载只删除本服务槽目录。

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::net::IpAddr;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use flate2::read::GzDecoder;
use futures_util::StreamExt;
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tar::Archive;
use uuid::Uuid;

use crate::catalog::{ModelChannel, ServiceEntry, VerifiedCatalog};

const MAX_EXTRACTED_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_EXTRACTED_ENTRIES: usize = 50_000;
const MAX_PATH_DEPTH: usize = 64;
const STATE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicenseAcceptance {
    pub service_id: String,
    pub version: String,
    pub license_name: String,
    pub terms_url: String,
    /// RFC3339 timestamp from the user's explicit confirmation.
    pub accepted_at: String,
}

impl LicenseAcceptance {
    fn validate_for(&self, entry: &ServiceEntry) -> Result<()> {
        if self.service_id != entry.id || self.version != entry.version {
            bail!("license acceptance does not match service version");
        }
        if self.license_name != entry.license.name {
            bail!("license acceptance does not match license name");
        }
        if self.terms_url != entry.terms_url {
            bail!("license acceptance does not match terms URL");
        }
        if self.accepted_at.trim().is_empty() {
            bail!("license acceptance has no timestamp");
        }
        chrono::DateTime::parse_from_rfc3339(&self.accepted_at)
            .context("license acceptance timestamp is not RFC3339")?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstalledService {
    pub entry: ServiceEntry,
    pub channel: ModelChannel,
    pub license_accepted_at: String,
    pub installed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRecord {
    pub id: String,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_version: Option<String>,
    pub versions: BTreeMap<String, InstalledService>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceState {
    pub schema_version: u32,
    pub services: BTreeMap<String, ServiceRecord>,
}

impl Default for ServiceState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            services: BTreeMap::new(),
        }
    }
}

pub struct ServiceManager {
    slot_root: PathBuf,
    platform: String,
    insecure_loopback_http: bool,
    http: reqwest::Client,
}

impl ServiceManager {
    /// `slot_root` 是 App 私有目录下的服务槽根；不放在 `/sdcard`。
    pub fn new(slot_root: impl Into<PathBuf>) -> Result<Self> {
        let slot_root = slot_root.into();
        fs::create_dir_all(&slot_root)
            .with_context(|| format!("create service slot {}", slot_root.display()))?;
        make_private_dir(&slot_root)?;
        let slot_root = fs::canonicalize(&slot_root)?;
        let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(900))
            .no_proxy()
            .build()
            .context("build service download client")?;
        Ok(Self {
            slot_root,
            platform,
            insecure_loopback_http: false,
            http,
        })
    }

    /// 仅用于本地测试：允许下载 `http://127.0.0.1`/`localhost`。
    #[cfg(test)]
    pub(crate) fn with_loopback_http(mut self) -> Self {
        self.insecure_loopback_http = true;
        self
    }

    pub fn platform(&self) -> &str {
        &self.platform
    }

    pub fn slot_root(&self) -> &Path {
        &self.slot_root
    }

    pub fn service_dir(&self, service_id: &str) -> PathBuf {
        self.slot_root.join("services").join(service_id)
    }

    pub fn home_dir(&self, service_id: &str) -> PathBuf {
        self.service_dir(service_id).join("home")
    }

    pub fn workspace_dir(&self, service_id: &str) -> PathBuf {
        self.service_dir(service_id).join("workspace")
    }

    pub fn version_dir(&self, service_id: &str, version: &str) -> PathBuf {
        self.service_dir(service_id).join("versions").join(version)
    }

    pub fn load_state(&self) -> Result<ServiceState> {
        let path = self.slot_root.join("state.json");
        if !path.exists() {
            return Ok(ServiceState::default());
        }
        let state: ServiceState =
            serde_json::from_slice(&fs::read(&path)?).context("parse service state")?;
        if state.schema_version != STATE_SCHEMA_VERSION {
            bail!(
                "unsupported service state schema version {}",
                state.schema_version
            );
        }
        Ok(state)
    }

    pub fn list_services(&self) -> Result<Vec<ServiceRecord>> {
        Ok(self.load_state()?.services.into_values().collect())
    }

    pub async fn install(
        &self,
        catalog: &VerifiedCatalog,
        service_id: &str,
        version: &str,
        acceptance: &LicenseAcceptance,
        channel: ModelChannel,
    ) -> Result<InstalledService> {
        let entry = catalog.get(service_id, version).ok_or_else(|| {
            anyhow::anyhow!("service {service_id} version {version} not in catalog")
        })?;
        entry.ensure_installable_for(&self.platform)?;
        if !entry.supports_channel(channel) {
            bail!("service {service_id} does not support model channel {channel:?}");
        }
        acceptance.validate_for(entry)?;

        let service_root = self.service_dir(service_id);
        let versions_dir = service_root.join("versions");
        let final_dir = versions_dir.join(version);
        if final_dir.exists() {
            bail!("service {service_id} version {version} is already installed");
        }
        let mut state = self.load_state()?;
        if state
            .services
            .get(service_id)
            .is_some_and(|record| record.versions.contains_key(version))
        {
            bail!("service {service_id} version {version} is already recorded");
        }

        ensure_not_symlink(&service_root, "service directory")?;
        fs::create_dir_all(&service_root)?;
        make_private_dir(&service_root)?;
        for directory in [
            service_root.join("home"),
            service_root.join("workspace"),
            versions_dir.clone(),
        ] {
            ensure_not_symlink(&directory, "service slot subdirectory")?;
            fs::create_dir_all(&directory)?;
            make_private_dir(&directory)?;
        }

        let temp_root = self.slot_root.join(".tmp");
        ensure_not_symlink(&temp_root, "download temp directory")?;
        fs::create_dir_all(&temp_root)?;
        make_private_dir(&temp_root)?;

        let archive_path = temp_root.join(format!(
            "{}-{}-{}.tar.gz",
            service_id,
            version,
            Uuid::new_v4().simple()
        ));
        let staging = versions_dir.join(format!(".staging-{}", Uuid::new_v4().simple()));

        let mut activated = false;
        let download_result = async {
            let url = Url::parse(&entry.artifact.url).context("parse artifact URL")?;
            self.check_download_url(&url)?;
            self.download_artifact(&url, entry, &archive_path).await?;
            fs::create_dir_all(&staging)?;
            make_private_dir(&staging)?;
            extract_targz(&archive_path, &staging)?;
            validate_entrypoint(&staging, entry)?;
            fs::rename(&staging, &final_dir).with_context(|| {
                format!(
                    "activate service {service_id} {version}: {} -> {}",
                    staging.display(),
                    final_dir.display()
                )
            })?;
            activated = true;
            make_private_dir(&final_dir)?;
            Ok::<(), anyhow::Error>(())
        }
        .await;

        let _ = fs::remove_file(&archive_path);
        if let Err(error) = download_result {
            let _ = fs::remove_dir_all(&staging);
            // Only remove the version directory we activated ourselves; a failed
            // rename may mean another install won the race.
            if activated {
                let _ = fs::remove_dir_all(&final_dir);
            }
            return Err(error);
        }
        let installed = InstalledService {
            entry: entry.clone(),
            channel,
            license_accepted_at: acceptance.accepted_at.clone(),
            installed_at: Utc::now().to_rfc3339(),
        };
        let record = state
            .services
            .entry(service_id.to_string())
            .or_insert_with(|| ServiceRecord {
                id: service_id.to_string(),
                enabled: false,
                active_version: None,
                versions: BTreeMap::new(),
            });
        record.active_version = Some(version.to_string());
        record
            .versions
            .insert(version.to_string(), installed.clone());
        if let Err(error) = self.save_state(&state) {
            let _ = fs::remove_dir_all(&final_dir);
            return Err(error);
        }
        Ok(installed)
    }

    pub fn set_enabled(&self, service_id: &str, enabled: bool) -> Result<()> {
        let mut state = self.load_state()?;
        let record = state
            .services
            .get_mut(service_id)
            .ok_or_else(|| anyhow::anyhow!("service {service_id} is not installed"))?;
        record.enabled = enabled;
        self.save_state(&state)
    }

    /// 一键卸载：删除服务的所有版本、home、workspace 和目录记录。
    pub fn remove_service(&self, service_id: &str) -> Result<()> {
        if !safe_component(service_id) {
            bail!("invalid service id {service_id:?}");
        }
        let root = self.service_dir(service_id);
        if root.exists() {
            ensure_not_symlink(&root, "service directory")?;
            fs::remove_dir_all(&root)
                .with_context(|| format!("remove service directory {}", root.display()))?;
        }
        let mut state = self.load_state()?;
        state.services.remove(service_id);
        self.save_state(&state)
    }

    fn save_state(&self, state: &ServiceState) -> Result<()> {
        let path = self.slot_root.join("state.json");
        let temp = self
            .slot_root
            .join(format!(".state-{}.json", Uuid::new_v4().simple()));
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)?;
        serde_json::to_writer_pretty(&mut file, state)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, &path)
            .with_context(|| format!("commit service state {}", path.display()))?;
        Ok(())
    }

    fn check_download_url(&self, url: &Url) -> Result<()> {
        match url.scheme() {
            "https" => Ok(()),
            "http" if self.insecure_loopback_http && is_loopback(url) => Ok(()),
            _ => bail!("service artifact URL must use https"),
        }
    }

    async fn download_artifact(
        &self,
        url: &Url,
        entry: &ServiceEntry,
        destination: &Path,
    ) -> Result<()> {
        let response = self
            .http
            .get(url.clone())
            .send()
            .await
            .with_context(|| format!("download service artifact from {url}"))?
            .error_for_status()
            .with_context(|| format!("service artifact server rejected {url}"))?;
        if let Some(length) = response.content_length()
            && length != entry.artifact.bytes
        {
            bail!(
                "artifact size mismatch: server says {length}, catalog says {}",
                entry.artifact.bytes
            );
        }

        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(destination)?;
        let mut hasher = Sha256::new();
        let mut bytes = 0u64;
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.context("read service artifact stream")?;
            bytes = bytes.saturating_add(chunk.len() as u64);
            if bytes > entry.artifact.bytes {
                bail!("artifact larger than catalog size {}", entry.artifact.bytes);
            }
            hasher.update(&chunk);
            io::Write::write_all(&mut file, &chunk)?;
        }
        file.sync_all()?;
        drop(file);
        if bytes != entry.artifact.bytes {
            bail!(
                "artifact ended at {bytes} bytes; expected {}",
                entry.artifact.bytes
            );
        }
        let actual = hex::encode(hasher.finalize());
        if actual != entry.artifact.sha256 {
            bail!(
                "artifact sha256 mismatch: expected {}, got {actual}",
                entry.artifact.sha256
            );
        }
        Ok(())
    }
}

fn is_loopback(url: &Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn ensure_not_symlink(path: &Path, label: &str) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() => {
            bail!("{label} must not be a symlink: {}", path.display())
        }
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error.into()),
    }
}

fn make_private_dir(path: &Path) -> Result<()> {
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn safe_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value != "."
        && value != ".."
        && !value.contains('/')
        && !value.contains('\\')
}

fn extract_targz(archive_path: &Path, destination: &Path) -> Result<()> {
    let file = File::open(archive_path)?;
    let decoder = GzDecoder::new(file);
    let mut archive = Archive::new(decoder);
    let mut entries = 0usize;
    let mut total = 0u64;

    for entry in archive.entries().context("iterate service archive")? {
        let mut entry = entry.context("read service archive entry")?;
        entries += 1;
        if entries > MAX_EXTRACTED_ENTRIES {
            bail!("service archive has more than {MAX_EXTRACTED_ENTRIES} entries");
        }
        let entry_type = entry.header().entry_type();
        if !entry_type.is_file() && !entry_type.is_dir() {
            bail!("service archive contains unsupported entry type (links/specials are rejected)");
        }
        let path = entry.path().context("read service archive path")?;
        let relative = checked_relative_path(&path)?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = destination.join(&relative);
        if entry_type.is_dir() {
            fs::create_dir_all(&target)?;
            make_private_dir(&target)?;
            continue;
        }

        let size = entry.size();
        total = total.saturating_add(size);
        if total > MAX_EXTRACTED_BYTES {
            bail!("service archive expands beyond {MAX_EXTRACTED_BYTES} bytes");
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut output = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&target)?;
        io::copy(&mut entry, &mut output)?;
        let mode = entry.header().mode().unwrap_or(0o600) & 0o777;
        let mut permissions = fs::metadata(&target)?.permissions();
        permissions.set_mode(mode);
        fs::set_permissions(&target, permissions)?;
    }
    Ok(())
}

fn checked_relative_path(path: &Path) -> Result<PathBuf> {
    if path.is_absolute() {
        bail!("service archive path must be relative: {}", path.display());
    }
    let mut relative = PathBuf::new();
    let mut depth = 0usize;
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::Normal(part) => {
                depth += 1;
                if depth > MAX_PATH_DEPTH {
                    bail!("service archive path exceeds max depth");
                }
                relative.push(part);
            }
            _ => bail!(
                "service archive path escapes service root: {}",
                path.display()
            ),
        }
    }
    Ok(relative)
}

fn validate_entrypoint(root: &Path, entry: &ServiceEntry) -> Result<()> {
    let relative = checked_relative_path(Path::new(&entry.artifact.entrypoint))
        .context("validate service entrypoint")?;
    let target = root.join(&relative);
    let metadata = fs::symlink_metadata(&target)
        .with_context(|| format!("entrypoint {} is missing", entry.artifact.entrypoint))?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        bail!(
            "entrypoint {} must be a regular file inside the service",
            entry.artifact.entrypoint
        );
    }
    if matches!(entry.artifact.runtime, crate::catalog::RuntimeKind::Native)
        && metadata.permissions().mode() & 0o111 == 0
    {
        bail!(
            "native entrypoint {} is not executable",
            entry.artifact.entrypoint
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{
        Artifact, ArtifactFormat, CATALOG_SCHEMA_VERSION, Capabilities, CatalogVerifier,
        LicenseInfo, Review, ReviewStatus, RuntimeKind, ServiceCatalog, ServiceEntry,
    };
    use axum::Router;
    use axum::body::Bytes;
    use axum::routing::get;
    use ed25519_dalek::{Signer, SigningKey};
    use flate2::Compression;
    use flate2::write::GzEncoder;
    use std::sync::Arc;
    use tokio::net::TcpListener;

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&[11u8; 32])
    }

    fn artifact_bytes() -> Vec<u8> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            let data = b"#!/bin/sh\necho demo\n";
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "bin/demo", &data[..])
                .unwrap();
            builder.finish().unwrap();
        }
        encoder.finish().unwrap()
    }

    fn sha256(bytes: &[u8]) -> String {
        hex::encode(Sha256::digest(bytes))
    }

    fn entry(url: String, artifact: &[u8]) -> ServiceEntry {
        ServiceEntry {
            id: "demo-cli".into(),
            display_name: "Demo CLI".into(),
            vendor: "Example".into(),
            description: "test service".into(),
            version: "1.2.3".into(),
            platform: format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH),
            artifact: Artifact {
                url,
                sha256: sha256(artifact),
                bytes: artifact.len() as u64,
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
        }
    }

    fn acceptance(entry: &ServiceEntry) -> LicenseAcceptance {
        LicenseAcceptance {
            service_id: entry.id.clone(),
            version: entry.version.clone(),
            license_name: entry.license.name.clone(),
            terms_url: entry.terms_url.clone(),
            accepted_at: "2026-12-28T00:00:00Z".into(),
        }
    }

    async fn serve(artifact: Arc<Vec<u8>>) -> (String, tokio::task::JoinHandle<()>) {
        let app = Router::new().route(
            "/demo.tar.gz",
            get(move || {
                let artifact = artifact.clone();
                async move { Bytes::from(artifact.as_ref().clone()) }
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{address}/demo.tar.gz"), server)
    }

    fn verified(entry: ServiceEntry) -> VerifiedCatalog {
        let catalog = ServiceCatalog {
            schema_version: CATALOG_SCHEMA_VERSION,
            key_id: "test-key".into(),
            issued_at: "2026-12-01T00:00:00Z".into(),
            expires_at: "2027-12-01T00:00:00Z".into(),
            services: vec![entry],
        };
        let bytes = serde_json::to_vec(&catalog).unwrap();
        let signature = signing_key().sign(&bytes);
        CatalogVerifier::new(
            "test-key",
            &hex::encode(signing_key().verifying_key().to_bytes()),
        )
        .unwrap()
        .verify(&bytes, &hex::encode(signature.to_bytes()))
        .unwrap()
    }

    #[tokio::test]
    async fn installs_from_signed_catalog_and_removes() {
        let artifact = Arc::new(artifact_bytes());
        let (url, server) = serve(artifact.clone()).await;
        let entry = entry(url, &artifact);
        let verified = verified(entry.clone());
        let dir = tempfile::tempdir().unwrap();
        let manager = ServiceManager::new(dir.path().join("slot"))
            .unwrap()
            .with_loopback_http();
        let installed = manager
            .install(
                &verified,
                "demo-cli",
                "1.2.3",
                &acceptance(&entry),
                ModelChannel::OwnAccount,
            )
            .await
            .unwrap();
        assert_eq!(installed.channel, ModelChannel::OwnAccount);
        assert!(
            manager
                .version_dir("demo-cli", "1.2.3")
                .join("bin/demo")
                .is_file()
        );
        assert!(manager.home_dir("demo-cli").is_dir());
        assert!(manager.workspace_dir("demo-cli").is_dir());
        let state = manager.load_state().unwrap();
        let record = state.services.get("demo-cli").unwrap();
        assert!(!record.enabled);
        assert_eq!(record.active_version.as_deref(), Some("1.2.3"));

        manager.set_enabled("demo-cli", true).unwrap();
        assert!(manager.load_state().unwrap().services["demo-cli"].enabled);
        manager.remove_service("demo-cli").unwrap();
        assert!(!manager.service_dir("demo-cli").exists());
        assert!(
            !manager
                .load_state()
                .unwrap()
                .services
                .contains_key("demo-cli")
        );
        server.abort();
    }

    #[tokio::test]
    async fn rejects_hash_mismatch_and_insecure_http() {
        let artifact = Arc::new(artifact_bytes());
        let (url, server) = serve(artifact.clone()).await;
        let entry = entry(url.clone(), &artifact);

        let bad_entry = {
            let mut bad = entry.clone();
            bad.artifact.sha256 = "00".repeat(32);
            bad
        };
        let verified_bad = verified(bad_entry);
        let dir = tempfile::tempdir().unwrap();
        let manager = ServiceManager::new(dir.path().join("slot"))
            .unwrap()
            .with_loopback_http();
        assert!(
            manager
                .install(
                    &verified_bad,
                    "demo-cli",
                    "1.2.3",
                    &acceptance(&entry),
                    ModelChannel::Gateway,
                )
                .await
                .is_err()
        );
        assert!(!manager.version_dir("demo-cli", "1.2.3").exists());

        let verified = verified(entry.clone());
        let strict = ServiceManager::new(dir.path().join("strict")).unwrap();
        assert!(
            strict
                .install(
                    &verified,
                    "demo-cli",
                    "1.2.3",
                    &acceptance(&entry),
                    ModelChannel::Gateway,
                )
                .await
                .is_err()
        );
        server.abort();
    }

    #[tokio::test]
    async fn rejects_wrong_license_acceptance() {
        let artifact = Arc::new(artifact_bytes());
        let (url, server) = serve(artifact.clone()).await;
        let entry = entry(url, &artifact);
        let verified = verified(entry.clone());
        let dir = tempfile::tempdir().unwrap();
        let manager = ServiceManager::new(dir.path().join("slot"))
            .unwrap()
            .with_loopback_http();
        let mut accept = acceptance(&entry);
        accept.license_name = "Apache-2.0".into();
        assert!(
            manager
                .install(
                    &verified,
                    "demo-cli",
                    "1.2.3",
                    &accept,
                    ModelChannel::Gateway,
                )
                .await
                .is_err()
        );
        server.abort();
    }

    #[test]
    fn rejects_links_and_path_traversal_in_archives() {
        let dir = tempfile::tempdir().unwrap();
        let destination = dir.path().join("out");
        fs::create_dir_all(&destination).unwrap();

        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        {
            let mut builder = tar::Builder::new(&mut encoder);
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Symlink);
            header.set_size(0);
            header.set_mode(0o777);
            builder
                .append_link(&mut header, "bin/demo", "../outside")
                .unwrap();
            builder.finish().unwrap();
        }
        let archive = dir.path().join("link.tar.gz");
        fs::write(&archive, encoder.finish().unwrap()).unwrap();
        assert!(extract_targz(&archive, &destination).is_err());

        let data = b"evil";
        let mut header = [0u8; 512];
        header[.."../escaped.txt".len()].copy_from_slice(b"../escaped.txt");
        header[100..108].copy_from_slice(b"0000644\0");
        header[108..116].copy_from_slice(b"0000000\0");
        header[116..124].copy_from_slice(b"0000000\0");
        header[124..136].copy_from_slice(format!("{:011o}\0", data.len()).as_bytes());
        header[136..148].copy_from_slice(b"00000000000\0");
        header[148..156].copy_from_slice(b"        ");
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        let checksum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        header[148..156].copy_from_slice(format!("{checksum:06o}\0 ").as_bytes());
        let mut tar_bytes = header.to_vec();
        tar_bytes.extend_from_slice(data);
        tar_bytes.resize(1024, 0);
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        io::Write::write_all(&mut encoder, &tar_bytes).unwrap();
        let archive = dir.path().join("traversal.tar.gz");
        fs::write(&archive, encoder.finish().unwrap()).unwrap();
        assert!(extract_targz(&archive, &destination).is_err());
        assert!(!dir.path().join("escaped.txt").exists());
    }

    #[tokio::test]
    async fn rejects_undeclared_model_channel() {
        let artifact = Arc::new(artifact_bytes());
        let (url, server) = serve(artifact.clone()).await;
        let mut entry = entry(url, &artifact);
        entry.model_channels = vec![ModelChannel::Gateway];
        let verified = verified(entry.clone());
        let dir = tempfile::tempdir().unwrap();
        let manager = ServiceManager::new(dir.path().join("slot"))
            .unwrap()
            .with_loopback_http();
        assert!(
            manager
                .install(
                    &verified,
                    "demo-cli",
                    "1.2.3",
                    &acceptance(&entry),
                    ModelChannel::OwnAccount,
                )
                .await
                .is_err()
        );
        server.abort();
    }
}
