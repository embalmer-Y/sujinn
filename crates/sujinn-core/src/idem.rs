//! 幂等键：带副作用的请求可以带 `idem`，重复提交返回第一次的结果。
//!
//! 键和结果存在数据库里，和业务写入在同一个事务内提交，所以重启后仍然有效。

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;

use crate::{Db, Result, now_ms};

/// 幂等键保留多久：10 分钟。
pub const IDEM_TTL_MS: i64 = 10 * 60 * 1000;
/// 幂等键的最大长度。
pub const MAX_KEY_LEN: usize = 200;

/// 查一个幂等键；过期的键顺手清掉。
pub fn get(db: &Db, key: &str) -> Result<Option<Value>> {
    let cutoff = now_ms() - IDEM_TTL_MS;
    db.with(|conn| {
        conn.execute(
            "DELETE FROM idem_keys WHERE created_at < ?1",
            params![cutoff],
        )?;
        let row: Option<String> = conn
            .query_row(
                "SELECT result FROM idem_keys WHERE key = ?1",
                params![key],
                |row| row.get(0),
            )
            .optional()?;
        Ok(row.and_then(|raw| serde_json::from_str(&raw).ok()))
    })
}

/// 在已有的连接或事务里记下幂等键和它的结果。
pub fn put(conn: &Connection, key: &str, value: &Value) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO idem_keys (key, created_at, result) VALUES (?1, ?2, ?3)",
        params![key, now_ms(), serde_json::to_string(value)?],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_survive_reopen_and_expire() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sujinn.db");
        let value = serde_json::json!({ "message_id": 7 });
        {
            let db = Db::open(&path).unwrap();
            assert!(get(&db, "k1").unwrap().is_none());
            db.with(|conn| put(conn, "k1", &value)).unwrap();
        }
        let db = Db::open(&path).unwrap();
        assert_eq!(get(&db, "k1").unwrap(), Some(value));

        // 手动把键改老，模拟过期。
        db.with(|conn| {
            conn.execute(
                "UPDATE idem_keys SET created_at = ?1",
                params![now_ms() - IDEM_TTL_MS - 1],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(get(&db, "k1").unwrap().is_none());
    }
}
