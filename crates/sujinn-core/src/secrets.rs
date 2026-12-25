//! 文件密钥：`$SUJINN_HOME/secrets/<NAME>`，权限 600。
//!
//! 密钥只通过环境变量注入要启动的子进程；`sujinnd` 自己不把它们放进进程环境。
//! 也可以给 `sujinnd` 设置 `SUJINN_<NAME>` 作为文件缺失时的后备。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::{CoreError, Result};

/// 允许从 `SUJINN_<NAME>` 环境变量回退读取的名字。任意名字请用文件存储，
/// 避免把 sujinn 自己的运行时变量（例如 `SUJINN_HOME`）误当成密钥注入子进程。
const ENV_FALLBACK_NAMES: &[&str] = &[
    "DEEPSEEK_API_KEY",
    "OPENAI_API_KEY",
    "ANTHROPIC_API_KEY",
    "GEMINI_API_KEY",
    "MEMORY_EMBEDDING_API_KEY",
];

#[derive(Debug, Clone)]
pub struct Secrets {
    dir: PathBuf,
}

impl Secrets {
    pub fn for_home(home: &Path) -> Self {
        Self {
            dir: home.join("secrets"),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn validate_name(name: &str) -> std::result::Result<(), String> {
        if name.is_empty() || name.len() > 64 {
            return Err("secret name must be 1–64 characters".to_string());
        }
        let mut chars = name.chars();
        let first = chars.next().expect("non-empty");
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err("secret name must start with a letter or underscore".to_string());
        }
        if !chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
            return Err("secret name may only contain letters, digits and underscores".to_string());
        }
        Ok(())
    }

    fn path(&self, name: &str) -> Result<PathBuf> {
        Self::validate_name(name).map_err(CoreError::Invalid)?;
        Ok(self.dir.join(name))
    }

    fn ensure_dir(&self) -> Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&self.dir, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }

    /// 文件里的密钥；没有时回退到 `SUJINN_<NAME>`。
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        let path = self.path(name)?;
        match std::fs::read_to_string(&path) {
            Ok(value) => Ok(Some(value)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(Self::env_fallback(name))
            }
            Err(error) => Err(CoreError::Io(error)),
        }
    }

    fn env_fallback(name: &str) -> Option<String> {
        std::env::var(format!("SUJINN_{name}"))
            .ok()
            .filter(|value| !value.is_empty())
    }

    /// 写一个密钥。空值会被拒绝；值保存为 600 权限，末尾的换行会去掉。
    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        let path = self.path(name)?;
        let value = value.trim_end_matches(['\r', '\n']);
        if value.trim().is_empty() {
            return Err(CoreError::Invalid("secret value is empty".to_string()));
        }
        self.ensure_dir()?;
        let temp = self
            .dir
            .join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
        let mut options = std::fs::OpenOptions::new();
        options.create_new(true).write(true);
        let mut file = options.open(&temp)?;
        {
            use std::io::Write;
            if let Err(error) = file
                .write_all(value.as_bytes())
                .and_then(|_| file.sync_all())
            {
                let _ = std::fs::remove_file(&temp);
                return Err(CoreError::Io(error));
            }
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(error) = std::fs::rename(&temp, &path) {
            let _ = std::fs::remove_file(&temp);
            return Err(CoreError::Io(error));
        }
        Ok(())
    }

    pub fn remove(&self, name: &str) -> Result<bool> {
        let path = self.path(name)?;
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(CoreError::Io(error)),
        }
    }

    fn file_names(&self) -> Result<Vec<String>> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Ok(Vec::new());
        };
        let mut names = Vec::new();
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            if Self::validate_name(&name).is_ok() && entry.path().is_file() {
                names.push(name);
            }
        }
        names.sort();
        Ok(names)
    }

    /// 名字 → 是否设置、来源（`file` / `env` / `none`）。不返回密钥值。
    pub fn statuses(&self, names: Option<&[String]>) -> Result<Vec<(String, bool, &'static str)>> {
        let requested: Vec<String> = match names {
            Some(names) => {
                for name in names {
                    Self::validate_name(name).map_err(CoreError::Invalid)?;
                }
                names.to_vec()
            }
            None => self.file_names()?,
        };
        let mut out = Vec::new();
        for name in requested {
            let path = self.dir.join(&name);
            if path.is_file() {
                out.push((name, true, "file"));
            } else if Self::env_fallback(&name).is_some() {
                out.push((name, true, "env"));
            } else {
                out.push((name, false, "none"));
            }
        }
        Ok(out)
    }

    /// 要注入子进程的环境变量：所有文件密钥，加上白名单里的 `SUJINN_<NAME>` 回退。
    pub fn environment(&self) -> Result<BTreeMap<String, String>> {
        let mut env = BTreeMap::new();
        for name in self.file_names()? {
            if let Ok(value) = std::fs::read_to_string(self.dir.join(&name)) {
                env.insert(name, value);
            }
        }
        for name in ENV_FALLBACK_NAMES {
            if env.contains_key(*name) {
                continue;
            }
            if let Some(value) = Self::env_fallback(name) {
                env.insert((*name).to_string(), value);
            }
        }
        Ok(env)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_validated() {
        assert!(Secrets::validate_name("DEEPSEEK_API_KEY").is_ok());
        assert!(Secrets::validate_name("_test1").is_ok());
        for bad in ["", "1abc", "a-b", "a b", "..", "a/b"] {
            assert!(Secrets::validate_name(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_are_private_and_status_never_returns_values() {
        let dir = tempfile::tempdir().unwrap();
        let secrets = Secrets::for_home(dir.path());
        assert!(secrets.set("DEEPSEEK_API_KEY", "sk-test\n").is_ok());
        assert_eq!(
            secrets.get("DEEPSEEK_API_KEY").unwrap().as_deref(),
            Some("sk-test")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(secrets.dir().join("DEEPSEEK_API_KEY"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        let statuses = secrets
            .statuses(Some(&[
                "DEEPSEEK_API_KEY".to_string(),
                "OTHER_KEY".to_string(),
            ]))
            .unwrap();
        assert_eq!(statuses[0], ("DEEPSEEK_API_KEY".to_string(), true, "file"));
        assert!(!statuses[1].1);
        assert!(secrets.set("EMPTY", " \n").is_err());
        assert!(
            secrets
                .environment()
                .unwrap()
                .contains_key("DEEPSEEK_API_KEY")
        );
        assert!(secrets.remove("DEEPSEEK_API_KEY").unwrap());
        assert!(!secrets.remove("DEEPSEEK_API_KEY").unwrap());
    }
}
