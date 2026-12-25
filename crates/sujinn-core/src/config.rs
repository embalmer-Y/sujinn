use std::path::{Path, PathBuf};

use crate::{CoreError, Result};

/// 数据目录的布局。
#[derive(Debug, Clone)]
pub struct Paths {
    /// 数据根目录，默认 `$SUJINN_HOME` 或 `~/.sujinn`。
    pub home: PathBuf,
    /// SQLite 数据库。
    pub db: PathBuf,
    /// 运行时目录（socket、临时文件），权限 700。
    pub run_dir: PathBuf,
    /// 服务端的 Unix socket。
    pub socket: PathBuf,
}

impl Paths {
    pub fn resolve(home: Option<&Path>) -> Result<Self> {
        let home = match home {
            Some(home) => home.to_path_buf(),
            None => match std::env::var_os("SUJINN_HOME") {
                Some(home) => PathBuf::from(home),
                None => home_dir()
                    .ok_or_else(|| {
                        CoreError::Invalid(
                            "cannot resolve the home directory; set SUJINN_HOME".into(),
                        )
                    })?
                    .join(".sujinn"),
            },
        };
        let run_dir = home.join("run");
        Ok(Self {
            db: home.join("sujinn.db"),
            socket: run_dir.join("sujinnd.sock"),
            run_dir,
            home,
        })
    }

    pub fn ensure_dirs(&self) -> Result<()> {
        std::fs::create_dir_all(&self.home)?;
        // 数据目录是服务端专用的：聊天、记忆、事件都在里面。
        make_private(&self.home)?;
        std::fs::create_dir_all(&self.run_dir)?;
        make_private(&self.run_dir)?;
        Ok(())
    }
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

#[cfg(unix)]
fn make_private(path: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

#[cfg(not(unix))]
fn make_private(_path: &Path) -> Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_home_wins() {
        let paths = Paths::resolve(Some(Path::new("/tmp/x"))).unwrap();
        assert_eq!(paths.home, PathBuf::from("/tmp/x"));
        assert_eq!(paths.db, PathBuf::from("/tmp/x/sujinn.db"));
        assert_eq!(paths.socket, PathBuf::from("/tmp/x/run/sujinnd.sock"));
    }

    #[cfg(unix)]
    #[test]
    fn run_dir_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::resolve(Some(&dir.path().join("home"))).unwrap();
        paths.ensure_dirs().unwrap();
        let mode = std::fs::metadata(&paths.run_dir)
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}
