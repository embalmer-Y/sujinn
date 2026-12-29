use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::UsageCounts;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub calls: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub reasoning_tokens: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCall {
    pub ts_ms: i64,
    pub model: String,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub total_tokens: u64,
    pub cache_read_tokens: u64,
    pub reasoning_tokens: u64,
}

/// 网关签发的短期任务令牌元数据。原始 token 永不写入数据库，只用
/// SHA-256 哈希关联 `gateway_usage` 中的逐次调用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskTokenRecord {
    pub token_id: String,
    pub task_id: String,
    pub purpose: String,
    pub models: Vec<String>,
    pub budget_tokens: u64,
    pub issued_at_ms: i64,
    pub expires_at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at_ms: Option<i64>,
}

#[derive(Clone)]
pub struct UsageLedger {
    conn: Arc<Mutex<Connection>>,
}

impl UsageLedger {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::from_conn(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::from_conn(Connection::open_in_memory()?)
    }

    fn from_conn(conn: Connection) -> Result<Self> {
        // The first experimental token-budget schema used budget_micros. Keep
        // those local tokens aside instead of silently applying the new schema
        // to their rows.
        let columns: Vec<String> = {
            let mut statement = conn.prepare("PRAGMA table_info(gateway_task_tokens)")?;
            let rows = statement.query_map([], |row| row.get::<_, String>(1))?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        if !columns.is_empty() && !columns.iter().any(|column| column == "budget_tokens") {
            conn.execute_batch(
                "ALTER TABLE gateway_task_tokens
                 RENAME TO gateway_task_tokens_micros_legacy;
                 DROP INDEX IF EXISTS gateway_task_tokens_task;",
            )?;
        }
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS gateway_usage (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                ts INTEGER NOT NULL,
                token_hash TEXT NOT NULL,
                model TEXT NOT NULL,
                prompt_tokens INTEGER NOT NULL,
                completion_tokens INTEGER NOT NULL,
                total_tokens INTEGER NOT NULL,
                cache_read_tokens INTEGER NOT NULL,
                reasoning_tokens INTEGER NOT NULL,
                raw_usage TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS gateway_usage_token
                ON gateway_usage(token_hash);
            CREATE TABLE IF NOT EXISTS gateway_task_tokens (
                token_hash TEXT PRIMARY KEY,
                token_id TEXT NOT NULL UNIQUE,
                task_id TEXT NOT NULL,
                purpose TEXT NOT NULL,
                models TEXT NOT NULL,
                budget_tokens INTEGER NOT NULL,
                issued_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                revoked_at INTEGER
            );
            CREATE INDEX IF NOT EXISTS gateway_task_tokens_task
                ON gateway_task_tokens(task_id);
            "#,
        )?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn record(
        &self,
        token_hash: &str,
        model: &str,
        usage: &UsageCounts,
        raw_usage: Option<&Value>,
        ts_ms: i64,
    ) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        conn.execute(
            "INSERT INTO gateway_usage (
                ts, token_hash, model, prompt_tokens, completion_tokens, total_tokens,
                cache_read_tokens, reasoning_tokens, raw_usage
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                ts_ms,
                token_hash,
                model,
                to_sql_u64(usage.prompt_tokens),
                to_sql_u64(usage.completion_tokens),
                to_sql_u64(usage.total_tokens),
                to_sql_u64(usage.cache_read_tokens),
                to_sql_u64(usage.reasoning_tokens),
                raw_usage
                    .map(std::string::ToString::to_string)
                    .unwrap_or_default(),
            ],
        )?;
        Ok(())
    }

    /// 按写入顺序返回某 token 的逐次模型调用用量与时间戳。
    pub fn calls(&self, token_hash: &str) -> Result<Vec<UsageCall>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        let mut statement = conn.prepare(
            "SELECT ts, model, prompt_tokens, completion_tokens, total_tokens,
                    cache_read_tokens, reasoning_tokens
             FROM gateway_usage WHERE token_hash = ?1 ORDER BY id ASC",
        )?;
        let rows = statement.query_map(params![token_hash], |row| {
            Ok(UsageCall {
                ts_ms: row.get(0)?,
                model: row.get(1)?,
                prompt_tokens: from_sql_u64(row.get(2)?),
                completion_tokens: from_sql_u64(row.get(3)?),
                total_tokens: from_sql_u64(row.get(4)?),
                cache_read_tokens: from_sql_u64(row.get(5)?),
                reasoning_tokens: from_sql_u64(row.get(6)?),
            })
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    }

    pub fn totals(&self, token_hash: &str) -> Result<UsageTotals> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        let totals = conn.query_row(
            "SELECT
                COUNT(*),
                COALESCE(SUM(prompt_tokens), 0),
                COALESCE(SUM(completion_tokens), 0),
                COALESCE(SUM(total_tokens), 0),
                COALESCE(SUM(cache_read_tokens), 0),
                COALESCE(SUM(reasoning_tokens), 0)
             FROM gateway_usage WHERE token_hash = ?1",
            params![token_hash],
            |row| {
                let calls: i64 = row.get(0)?;
                let prompt_tokens: i64 = row.get(1)?;
                let completion_tokens: i64 = row.get(2)?;
                let total_tokens: i64 = row.get(3)?;
                let cache_read_tokens: i64 = row.get(4)?;
                let reasoning_tokens: i64 = row.get(5)?;
                Ok(UsageTotals {
                    calls: from_sql_u64(calls),
                    prompt_tokens: from_sql_u64(prompt_tokens),
                    completion_tokens: from_sql_u64(completion_tokens),
                    total_tokens: from_sql_u64(total_tokens),
                    cache_read_tokens: from_sql_u64(cache_read_tokens),
                    reasoning_tokens: from_sql_u64(reasoning_tokens),
                })
            },
        )?;
        Ok(totals)
    }

    pub fn insert_task_token(&self, token_hash: &str, record: &TaskTokenRecord) -> Result<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        conn.execute(
            "INSERT INTO gateway_task_tokens (
                token_hash, token_id, task_id, purpose, models, budget_tokens,
                issued_at, expires_at, revoked_at
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                token_hash,
                record.token_id,
                record.task_id,
                record.purpose,
                serde_json::to_string(&record.models)?,
                to_sql_u64(record.budget_tokens),
                record.issued_at_ms,
                record.expires_at_ms,
                record.revoked_at_ms,
            ],
        )?;
        Ok(())
    }

    pub fn task_token(&self, token_hash: &str) -> Result<Option<TaskTokenRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        let mut statement = conn.prepare(
            "SELECT token_id, task_id, purpose, models, budget_tokens,
                    issued_at, expires_at, revoked_at
             FROM gateway_task_tokens WHERE token_hash = ?1",
        )?;
        let mut rows = statement.query(params![token_hash])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let models: String = row.get(3)?;
        Ok(Some(TaskTokenRecord {
            token_id: row.get(0)?,
            task_id: row.get(1)?,
            purpose: row.get(2)?,
            models: serde_json::from_str(&models)?,
            budget_tokens: from_sql_u64(row.get(4)?),
            issued_at_ms: row.get(5)?,
            expires_at_ms: row.get(6)?,
            revoked_at_ms: row.get(7)?,
        }))
    }

    /// 撤销指定 token_id；返回是否找到未撤销记录。
    pub fn revoke_task_token(&self, token_id: &str, revoked_at_ms: i64) -> Result<bool> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| anyhow!("usage ledger lock poisoned"))?;
        let changed = conn.execute(
            "UPDATE gateway_task_tokens SET revoked_at = ?1
             WHERE token_id = ?2 AND revoked_at IS NULL",
            params![revoked_at_ms, token_id],
        )?;
        Ok(changed > 0)
    }
}

fn to_sql_u64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_sql_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_micros_token_table_is_archived_and_new_budget_is_tokens() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            r#"
            CREATE TABLE gateway_task_tokens (
                token_hash TEXT PRIMARY KEY,
                token_id TEXT NOT NULL UNIQUE,
                task_id TEXT NOT NULL,
                purpose TEXT NOT NULL,
                models TEXT NOT NULL,
                budget_micros INTEGER NOT NULL,
                issued_at INTEGER NOT NULL,
                expires_at INTEGER NOT NULL,
                revoked_at INTEGER
            );
            CREATE INDEX gateway_task_tokens_task
                ON gateway_task_tokens(task_id);
            "#,
        )
        .unwrap();
        let ledger = UsageLedger::from_conn(conn).unwrap();
        let record = TaskTokenRecord {
            token_id: "tok-1".into(),
            task_id: "task-1".into(),
            purpose: "task".into(),
            models: vec!["mock-model".into()],
            budget_tokens: 123,
            issued_at_ms: 1,
            expires_at_ms: 2,
            revoked_at_ms: None,
        };
        ledger.insert_task_token("hash-1", &record).unwrap();
        assert_eq!(ledger.task_token("hash-1").unwrap(), Some(record));

        let conn = ledger.conn.lock().unwrap();
        let legacy: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'table' AND name = 'gateway_task_tokens_micros_legacy'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(legacy, 1);
        let new_column: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('gateway_task_tokens')
                 WHERE name = 'budget_tokens'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(new_column, 1);
    }
}
