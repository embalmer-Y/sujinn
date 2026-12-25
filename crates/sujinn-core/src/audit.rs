use crate::{Db, Result, now_ms};
use sujinn_proto::methods::AuditEntry;

/// 写一条审计记录：谁、做了什么、对谁。
pub fn audit(db: &Db, actor: &str, action: &str, target: Option<&str>) -> Result<()> {
    db.with(|conn| {
        conn.execute(
            "INSERT INTO audit (ts, actor, action, target) VALUES (?1, ?2, ?3, ?4)",
            rusqlite::params![now_ms(), actor, action, target],
        )?;
        Ok(())
    })
}

/// 最近的审计记录，可按 action 过滤。
pub fn list(db: &Db, action: Option<&str>, limit: u32) -> Result<Vec<AuditEntry>> {
    let limit = i64::from(limit.clamp(1, 500));
    db.with(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, ts, actor, action, target, before, after FROM audit
             WHERE (?1 IS NULL OR action = ?1) ORDER BY id DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![action, limit], |row| {
            Ok(AuditEntry {
                id: row.get(0)?,
                ts: row.get(1)?,
                actor: row.get(2)?,
                action: row.get(3)?,
                target: row.get(4)?,
                before: row.get(5)?,
                after: row.get(6)?,
            })
        })?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audit_rows_are_kept() {
        let db = Db::open_in_memory().unwrap();
        audit(&db, "local", "pairing.offer_created", Some("offer-1")).unwrap();
        audit(&db, "device:d1", "auth.device_revoked", Some("d1")).unwrap();
        let rows: Vec<(String, String, Option<String>)> = db
            .with(|conn| {
                let mut stmt =
                    conn.prepare("SELECT actor, action, target FROM audit ORDER BY id ASC")?;
                let mapped =
                    stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
                let mut out = Vec::new();
                for row in mapped {
                    out.push(row?);
                }
                Ok(out)
            })
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].1, "pairing.offer_created");
        assert_eq!(rows[1].0, "device:d1");
        assert_eq!(rows[1].2.as_deref(), Some("d1"));
        let listed = list(&db, None, 10).unwrap();
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].actor, "device:d1");
        assert_eq!(
            list(&db, Some("pairing.offer_created"), 10).unwrap().len(),
            1
        );
    }
}
