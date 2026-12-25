//! 设置表：键值对，带修改时间和修改者。
//!
//! 目前只有主 Bot 的会话 id 等少数键；M6 的设置与审计会在此基础上扩展。

use rusqlite::{Connection, OptionalExtension, params};

use crate::{CoreError, Db, Result, now_ms};

/// 一项公开设置：键、代码默认值和类型。
#[derive(Debug, Clone, Copy)]
pub struct SettingDef {
    pub key: &'static str,
    pub default: &'static str,
    /// `enum`、`bool`、`int`、`string` 或 `list`。
    pub kind: &'static str,
    /// 枚举键的允许值（逗号分隔）；其他类型为空。
    pub allowed: &'static str,
    pub min: i64,
    pub max: i64,
}

const fn def(
    key: &'static str,
    default: &'static str,
    kind: &'static str,
    allowed: &'static str,
    min: i64,
    max: i64,
) -> SettingDef {
    SettingDef {
        key,
        default,
        kind,
        allowed,
        min,
        max,
    }
}

/// 公开给设置接口的键。内部键（会话 id、游标等）不在这里。
pub const KNOWN: &[SettingDef] = &[
    def("approval.policy", "plan", "enum", "auto,plan,step", 0, 0),
    def("approval.auto_accept", "false", "bool", "", 0, 0),
    def("approval.dangerous_actions", "merge", "list", "", 0, 0),
    def(
        "approval.permission_timeout_secs",
        "600",
        "int",
        "",
        1,
        86_400,
    ),
    def("limits.max_bots_per_task", "5", "int", "", 1, 16),
    def("limits.max_subtasks_per_task", "12", "int", "", 1, 50),
    def("limits.max_parallel_workers", "3", "int", "", 1, 16),
    def("limits.max_attempts", "2", "int", "", 1, 10),
    def("limits.stall_warn_secs", "1200", "int", "", 1, 86_400),
    def("limits.stall_kill_secs", "3600", "int", "", 1, 7 * 86_400),
    def("budget.task_tokens", "0", "int", "", 0, 1_000_000_000),
    def("budget.daily_tokens", "0", "int", "", 0, 1_000_000_000),
    def("workspace.worktree_root", "", "string", "", 0, 0),
    def("workspace.branch_prefix", "sujinn/", "string", "", 0, 0),
    def("workspace.cleanup_days", "7", "int", "", 0, 3650),
    def("lead.backend", "dsh", "enum", "dsh,stub", 0, 0),
    def("lead.model", "", "string", "", 0, 0),
    def("worker.default_backend", "dsh", "string", "", 0, 0),
    def("worker.allowed_commands", "", "list", "", 0, 0),
    def("worker.denied_commands", "", "list", "", 0, 0),
    def(
        "memory.embedding_provider",
        "local",
        "enum",
        "local,api,ollama,none",
        0,
        0,
    ),
    def("memory.embedding_api_url", "", "string", "", 0, 0),
    def("memory.embedding_api_model", "", "string", "", 0, 0),
    def(
        "memory.ollama_url",
        "http://127.0.0.1:11434",
        "string",
        "",
        0,
        0,
    ),
    def(
        "memory.ollama_model",
        "qwen3-embedding:0.6b",
        "string",
        "",
        0,
        0,
    ),
    def("memory.query_instruction", "", "string", "", 0, 0),
    def(
        "memory.consolidate_every_messages",
        "30",
        "int",
        "",
        1,
        1000,
    ),
    def(
        "memory.idle_consolidate_secs",
        "10800",
        "int",
        "",
        0,
        30 * 86_400,
    ),
    def(
        "memory.consolidation_retry_secs",
        "1800",
        "int",
        "",
        0,
        86_400,
    ),
    def("server.bind", "127.0.0.1", "string", "", 0, 0),
    def("server.port", "8787", "int", "", 0, 65_535),
    def("server.public_url", "", "string", "", 0, 0),
    def("server.allowed_origins", "", "list", "", 0, 0),
];

pub fn known(key: &str) -> Option<&'static SettingDef> {
    KNOWN.iter().find(|item| item.key == key)
}

/// 生效值：数据库里的覆盖值，否则代码默认值。未知键返回 `None`。
pub fn effective(db: &Db, key: &str) -> Result<Option<String>> {
    let Some(item) = known(key) else {
        return Ok(None);
    };
    Ok(Some(
        get(db, key)?.unwrap_or_else(|| item.default.to_string()),
    ))
}

/// 校验一个公开设置。未知键和非法值都返回 `Invalid`。
pub fn validate(key: &str, value: &str) -> Result<()> {
    let Some(item) = known(key) else {
        return Err(CoreError::Invalid(format!("unknown setting: {key}")));
    };
    match item.kind {
        "enum" => {
            if !item
                .allowed
                .split(',')
                .any(|allowed| allowed == value.trim())
            {
                return Err(CoreError::Invalid(format!(
                    "{key} must be one of {}",
                    item.allowed.replace(',', ", ")
                )));
            }
        }
        "bool" => {
            if !matches!(value.trim(), "true" | "false") {
                return Err(CoreError::Invalid(format!("{key} must be true or false")));
            }
        }
        "int" => {
            let parsed: i64 = value
                .trim()
                .parse()
                .map_err(|_| CoreError::Invalid(format!("{key} must be an integer")))?;
            if parsed < item.min || parsed > item.max {
                return Err(CoreError::Invalid(format!(
                    "{key} must be between {} and {}",
                    item.min, item.max
                )));
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn get(db: &Db, key: &str) -> Result<Option<String>> {
    db.with(|conn| get_in(conn, key))
}

pub fn get_in(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()?)
}

/// 数据库里的覆盖值及它的元数据。
pub fn stored(db: &Db, key: &str) -> Result<Option<(String, i64, String)>> {
    db.with(|conn| {
        Ok(conn
            .query_row(
                "SELECT value, updated_at, updated_by FROM settings WHERE key = ?1",
                params![key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?)
    })
}

pub fn set(db: &Db, key: &str, value: &str, by: &str) -> Result<()> {
    let previous = get(db, key)?;
    db.with(|conn| {
        conn.execute(
            "INSERT INTO settings (key, value, updated_at, updated_by) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            params![key, value, now_ms(), by],
        )?;
        conn.execute(
            "INSERT INTO audit (ts, actor, action, target, before, after) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![now_ms(), by, "settings.set", key, previous, value],
        )?;
        Ok(())
    })
}

pub fn remove(db: &Db, key: &str, by: &str) -> Result<()> {
    let previous = get(db, key)?;
    if previous.is_none() {
        return Ok(());
    }
    db.with(|conn| {
        conn.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
        conn.execute(
            "INSERT INTO audit (ts, actor, action, target, before, after) VALUES (?1, ?2, ?3, ?4, ?5, NULL)",
            params![now_ms(), by, "settings.remove", key, previous],
        )?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit;

    #[test]
    fn set_overwrites_and_audits() {
        let db = Db::open_in_memory().unwrap();
        assert_eq!(get(&db, "lead.session_id").unwrap(), None);
        set(&db, "lead.session_id", "s1", "lead").unwrap();
        assert_eq!(get(&db, "lead.session_id").unwrap().as_deref(), Some("s1"));
        set(&db, "lead.session_id", "s2", "lead").unwrap();
        assert_eq!(get(&db, "lead.session_id").unwrap().as_deref(), Some("s2"));

        let rows: i64 = db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM audit WHERE target = 'lead.session_id'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(rows, 2);
        // audit 模块能照常写其他记录。
        audit(&db, "local", "pairing.offer_created", Some("offer")).unwrap();
    }

    #[test]
    fn remove_deletes_only_existing_keys() {
        let db = Db::open_in_memory().unwrap();
        remove(&db, "missing", "lead").unwrap();
        set(&db, "k", "v", "lead").unwrap();
        remove(&db, "k", "lead").unwrap();
        assert_eq!(get(&db, "k").unwrap(), None);
        let audits: i64 = db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM audit WHERE action = 'settings.remove'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(audits, 1);
    }
}
