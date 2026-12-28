//! sujinn 的领域与存储层：路径、数据库、事件日志、消息。
//!
//! 这一层不依赖 HTTP 或具体进程，任何服务端或工具都能用。

pub mod approvals;
pub mod audit;
pub mod auth;
pub mod config;
pub mod cost;
pub mod db;
pub mod error;
pub mod events;
pub mod idem;
pub mod lock;
pub mod memory;
pub mod messages;
pub mod secrets;
pub mod settings;
pub mod workspace;

pub use audit::audit;
pub use auth::{AuthError, AuthStore, Device, Offer, Principal};
pub use config::Paths;
pub use db::Db;
pub use error::{CoreError, Result};
pub use events::EventLog;
pub use lock::InstanceLock;
pub use secrets::Secrets;

use std::time::{SystemTime, UNIX_EPOCH};

/// 当前时间，毫秒时间戳。
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_ms_is_after_2026() {
        // 2026-01-01T00:00:00Z
        assert!(now_ms() > 1_766_000_000_000);
    }
}
