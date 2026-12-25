use rusqlite::Connection;
use sujinn_proto::methods::Message;

use crate::{Db, Result, now_ms};

pub fn add(db: &Db, role: &str, content: &str) -> Result<Message> {
    db.with(|conn| add_in(conn, role, content))
}

/// 在已有的连接或事务里追加一条消息。
pub fn add_in(conn: &Connection, role: &str, content: &str) -> Result<Message> {
    let ts = now_ms();
    conn.execute(
        "INSERT INTO messages (ts, role, content) VALUES (?1, ?2, ?3)",
        rusqlite::params![ts, role, content],
    )?;
    let id = conn.last_insert_rowid();
    Ok(Message {
        id,
        ts,
        role: role.to_string(),
        content: content.to_string(),
    })
}

/// 最新的 `limit` 条消息，`before` 之前的；按时间升序返回。
pub fn list(db: &Db, before: Option<i64>, limit: u32) -> Result<Vec<Message>> {
    let limit = i64::from(limit.clamp(1, 500));
    let before = before.unwrap_or(i64::MAX);
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, ts, role, content FROM messages WHERE id < ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![before, limit], |row| {
            Ok(Message {
                id: row.get(0)?,
                ts: row.get(1)?,
                role: row.get(2)?,
                content: row.get(3)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out.reverse();
        Ok(out)
    })
}

pub fn count(db: &Db) -> Result<i64> {
    db.with(|conn| Ok(conn.query_row("SELECT count(*) FROM messages", [], |row| row.get(0))?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_returns_the_newest_page_in_ascending_order() {
        let db = Db::open_in_memory().unwrap();
        for n in 1..=5 {
            add(&db, "user", &format!("m{n}")).unwrap();
        }
        let all = list(&db, None, 10).unwrap();
        assert_eq!(
            all.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            vec!["m1", "m2", "m3", "m4", "m5"]
        );

        let last_two = list(&db, None, 2).unwrap();
        assert_eq!(
            last_two
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>(),
            vec!["m4", "m5"]
        );

        let before_four = list(&db, Some(4), 10).unwrap();
        assert_eq!(
            before_four
                .iter()
                .map(|m| m.content.as_str())
                .collect::<Vec<_>>(),
            vec!["m1", "m2", "m3"]
        );
        assert_eq!(count(&db).unwrap(), 5);
    }
}
