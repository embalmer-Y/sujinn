//! 客户端配置：已配对的服务端和设备令牌。
//!
//! 默认位置 `~/.config/sujinn/client.json`，可用 `SUJINN_CLIENT_CONFIG` 改。文件权限 600。

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerEntry {
    pub device_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ClientConfig {
    /// 默认连接的服务端。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// 服务端地址 → 设备令牌。
    #[serde(default)]
    pub servers: BTreeMap<String, ServerEntry>,
}

pub fn path() -> PathBuf {
    if let Some(path) = std::env::var_os("SUJINN_CLIENT_CONFIG") {
        return PathBuf::from(path);
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("sujinn").join("client.json")
}

pub fn load() -> ClientConfig {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

pub fn save(config: &ClientConfig) -> Result<()> {
    let path = path();
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let data = serde_json::to_vec_pretty(config)?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path)?;
    std::io::Write::write_all(&mut file, &data)?;
    Ok(())
}

pub fn token_for(server: &str) -> Option<String> {
    load()
        .servers
        .get(server)
        .map(|entry| entry.device_token.clone())
}

/// 配置里的默认服务端和它的令牌。
pub fn default_server() -> Option<(String, Option<String>)> {
    let config = load();
    let server = config.default?;
    let token = config
        .servers
        .get(&server)
        .map(|entry| entry.device_token.clone());
    Some((server, token))
}

pub fn upsert(server: &str, device_token: &str, label: Option<String>) -> Result<()> {
    let mut config = load();
    config.servers.insert(
        server.to_string(),
        ServerEntry {
            device_token: device_token.to_string(),
            label,
        },
    );
    config.default = Some(server.to_string());
    save(&config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client.json");
        // 测试里用环境变量改路径；并行测试不会互相干扰，因为各自用临时目录。
        unsafe { std::env::set_var("SUJINN_CLIENT_CONFIG", &path) };
        assert!(load().servers.is_empty());
        upsert("ws://127.0.0.1:8787/rpc", "abc", Some("laptop".into())).unwrap();
        assert_eq!(token_for("ws://127.0.0.1:8787/rpc").as_deref(), Some("abc"));
        assert_eq!(
            default_server(),
            Some((
                "ws://127.0.0.1:8787/rpc".to_string(),
                Some("abc".to_string())
            ))
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        unsafe { std::env::remove_var("SUJINN_CLIENT_CONFIG") };
    }
}
