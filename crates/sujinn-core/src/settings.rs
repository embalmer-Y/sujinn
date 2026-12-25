//! 设置表：键值对，带修改时间和修改者。
//!
//! 目前只有主 Bot 的会话 id 等少数键；M6 的设置与审计会在此基础上扩展。

use rusqlite::{Connection, OptionalExtension, params};

use crate::{Db, Result, now_ms};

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
