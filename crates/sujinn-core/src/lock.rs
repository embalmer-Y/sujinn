use std::fs::{File, OpenOptions};
use std::path::Path;

use fs2::FileExt;

use crate::{CoreError, Result};

/// 数据目录的实例锁：同一数据目录同时只能有一个 `sujinnd`。
///
/// 锁由操作系统持有，进程退出（包括崩溃）时自动释放，不需要清理过期锁。
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    pub fn acquire(path: &Path) -> Result<Self> {
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        if file.try_lock_exclusive().is_err() {
            return Err(CoreError::Invalid(format!(
                "another sujinnd is already using this data directory (lock file: {})",
                path.display()
            )));
        }
        make_private(path);
        Ok(Self { _file: file })
    }
}

#[cfg(unix)]
fn make_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn make_private(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_holder_is_refused_until_the_first_drops() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sujinnd.lock");
        let first = InstanceLock::acquire(&path).unwrap();
        let error = InstanceLock::acquire(&path).unwrap_err();
        assert!(error.to_string().contains("another sujinnd"), "{error}");
        drop(first);
        InstanceLock::acquire(&path).unwrap();
    }
}
