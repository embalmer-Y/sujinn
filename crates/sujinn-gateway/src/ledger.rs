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
}

fn to_sql_u64(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

fn from_sql_u64(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}
