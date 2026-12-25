//! 审批的数据库读写。审批状态的变化由调用方在事务里同时追加事件。

use rusqlite::{Connection, OptionalExtension, params};
use sujinn_proto::methods::Approval;

use crate::{CoreError, Db, Result, now_ms};

const COLUMNS: &str = "id, kind, status, title, detail, task_id, subtask_id, payload, created_at, resolved_at, resolved_by, decision, reason";

pub fn insert_in(
    conn: &Connection,
    kind: &str,
    title: &str,
    detail: Option<&str>,
    task_id: Option<&str>,
    subtask_id: Option<&str>,
    payload: &serde_json::Value,
) -> Result<Approval> {
    let id = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    conn.execute(
        "INSERT INTO approvals (id, kind, status, title, detail, task_id, subtask_id, payload, created_at)
         VALUES (?1, ?2, 'pending', ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            kind,
            title,
            detail,
            task_id,
            subtask_id,
            serde_json::to_string(payload)?,
            now
        ],
    )?;
    Ok(Approval {
        id,
        kind: kind.to_string(),
        status: "pending".to_string(),
        title: title.to_string(),
        detail: detail.map(str::to_string),
        task_id: task_id.map(str::to_string),
        subtask_id: subtask_id.map(str::to_string),
        payload: payload.clone(),
        created_at: now,
        resolved_at: None,
        resolved_by: None,
        decision: None,
        reason: None,
    })
}

fn row_to_approval(row: &rusqlite::Row<'_>) -> rusqlite::Result<Approval> {
    let payload: String = row.get(7)?;
    Ok(Approval {
        id: row.get(0)?,
        kind: row.get(1)?,
        status: row.get(2)?,
        title: row.get(3)?,
        detail: row.get(4)?,
        task_id: row.get(5)?,
        subtask_id: row.get(6)?,
        payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::Null),
        created_at: row.get(8)?,
        resolved_at: row.get(9)?,
        resolved_by: row.get(10)?,
        decision: row.get(11)?,
        reason: row.get(12)?,
    })
}

pub fn fetch_in(conn: &Connection, id: &str) -> Result<Option<Approval>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM approvals WHERE id = ?1"),
            params![id],
            row_to_approval,
        )
        .optional()?)
}

pub fn fetch(db: &Db, id: &str) -> Result<Option<Approval>> {
    db.with(|conn| fetch_in(conn, id))
}

pub fn list(
    db: &Db,
    status: Option<&str>,
    task_id: Option<&str>,
    limit: u32,
) -> Result<Vec<Approval>> {
    let limit = i64::from(limit.clamp(1, 500));
    db.with(|conn| {
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM approvals
                 WHERE (?1 IS NULL OR status = ?1) AND (?2 IS NULL OR task_id = ?2)
                 ORDER BY created_at DESC, rowid DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![status, task_id, limit], row_to_approval)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    })
}

/// 把一个待处理的审批改成 `approved` 或 `rejected`。已经处理过时返回 `NotFound`。
pub fn resolve_in(
    conn: &Connection,
    id: &str,
    approved: bool,
    actor: &str,
    reason: Option<&str>,
) -> Result<Approval> {
    let (status, decision) = if approved {
        ("approved", "approved")
    } else {
        ("rejected", "rejected")
    };
    let changed = conn.execute(
        "UPDATE approvals SET status = ?1, decision = ?2, resolved_at = ?3, resolved_by = ?4, reason = ?5
         WHERE id = ?6 AND status = 'pending'",
        params![status, decision, now_ms(), actor, reason, id],
    )?;
    if changed == 0 {
        return Err(CoreError::NotFound(format!("approval {id} is not pending")));
    }
    fetch_in(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("no approval {id}")))
}

/// 把待处理的审批标成过期。
pub fn expire_in(conn: &Connection, id: &str, reason: &str) -> Result<Option<Approval>> {
    let changed = conn.execute(
        "UPDATE approvals SET status = 'expired', decision = 'expired', resolved_at = ?1, resolved_by = 'system', reason = ?2
         WHERE id = ?3 AND status = 'pending'",
        params![now_ms(), reason, id],
    )?;
    if changed == 0 {
        return Ok(None);
    }
    fetch_in(conn, id)
}

/// 任务被取消时，把这个任务所有待处理的审批标成 `cancelled`。
pub fn cancel_pending_for_task_in(conn: &Connection, task_id: &str) -> Result<Vec<Approval>> {
    let pending = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM approvals WHERE task_id = ?1 AND status = 'pending'"
        ))?;
        let rows = stmt.query_map(params![task_id], row_to_approval)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };
    let now = now_ms();
    let mut cancelled = Vec::new();
    for approval in pending {
        let changed = conn.execute(
            "UPDATE approvals SET status = 'cancelled', decision = 'cancelled', resolved_at = ?1,
                 resolved_by = 'system', reason = 'task cancelled' WHERE id = ?2 AND status = 'pending'",
            params![now, approval.id],
        )?;
        if changed > 0
            && let Some(updated) = fetch_in(conn, &approval.id)?
        {
            cancelled.push(updated);
        }
    }
    Ok(cancelled)
}

/// 任务暂停时，worker 已经停了，之前等待的权限审批不再有等待者。
pub fn cancel_pending_permissions_for_task_in(
    conn: &Connection,
    task_id: &str,
) -> Result<Vec<Approval>> {
    let pending = {
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLUMNS} FROM approvals WHERE task_id = ?1 AND status = 'pending' AND kind = 'permission'"
        ))?;
        let rows = stmt.query_map(params![task_id], row_to_approval)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        out
    };
    let now = now_ms();
    let mut cancelled = Vec::new();
    for approval in pending {
        let changed = conn.execute(
            "UPDATE approvals SET status = 'cancelled', decision = 'cancelled', resolved_at = ?1,
                 resolved_by = 'system', reason = 'task paused' WHERE id = ?2 AND status = 'pending'",
            params![now, approval.id],
        )?;
        if changed > 0
            && let Some(updated) = fetch_in(conn, &approval.id)?
        {
            cancelled.push(updated);
        }
    }
    Ok(cancelled)
}

pub fn has_pending(
    conn: &Connection,
    kind: &str,
    task_id: Option<&str>,
    subtask_id: Option<&str>,
) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT count(*) FROM approvals WHERE kind = ?1 AND status = 'pending'
           AND (?2 IS NULL OR task_id = ?2) AND (?3 IS NULL OR subtask_id = ?3)",
        params![kind, task_id, subtask_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

pub fn pending_for_subtask(
    conn: &Connection,
    kind: &str,
    subtask_id: &str,
) -> Result<Option<Approval>> {
    Ok(conn
        .query_row(
            &format!(
                "SELECT {COLUMNS} FROM approvals WHERE kind = ?1 AND status = 'pending' AND subtask_id = ?2
                 ORDER BY created_at DESC, rowid DESC LIMIT 1"
            ),
            params![kind, subtask_id],
            row_to_approval,
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_are_inserted_listed_and_resolved_once() {
        let db = Db::open_in_memory().unwrap();
        let approval = db
            .with(|conn| {
                insert_in(
                    conn,
                    "task_plan",
                    "计划",
                    Some("细节"),
                    Some("t1"),
                    None,
                    &serde_json::json!({"a": 1}),
                )
            })
            .unwrap();
        assert_eq!(approval.status, "pending");
        let listed = list(&db, Some("pending"), Some("t1"), 10).unwrap();
        assert_eq!(listed.len(), 1);
        let resolved = db
            .with(|conn| resolve_in(conn, &approval.id, true, "local", Some("好的")))
            .unwrap();
        assert_eq!(resolved.status, "approved");
        assert_eq!(resolved.resolved_by.as_deref(), Some("local"));
        assert_eq!(resolved.decision.as_deref(), Some("approved"));
        assert!(
            db.with(|conn| resolve_in(conn, &approval.id, false, "local", None))
                .is_err()
        );
        assert_eq!(list(&db, Some("pending"), None, 10).unwrap().len(), 0);
    }

    #[test]
    fn cancelling_a_task_clears_its_pending_approvals() {
        let db = Db::open_in_memory().unwrap();
        let approval = db
            .with(|conn| {
                insert_in(
                    conn,
                    "task_plan",
                    "计划",
                    None,
                    Some("t1"),
                    None,
                    &serde_json::Value::Null,
                )
            })
            .unwrap();
        let cancelled = db
            .with(|conn| cancel_pending_for_task_in(conn, "t1"))
            .unwrap();
        assert_eq!(cancelled.len(), 1);
        assert_eq!(cancelled[0].status, "cancelled");
        assert_eq!(
            fetch(&db, &approval.id).unwrap().unwrap().status,
            "cancelled"
        );
    }

    #[test]
    fn expire_only_touches_pending_rows() {
        let db = Db::open_in_memory().unwrap();
        let approval = db
            .with(|conn| {
                insert_in(
                    conn,
                    "permission",
                    "允许",
                    None,
                    None,
                    None,
                    &serde_json::Value::Null,
                )
            })
            .unwrap();
        let expired = db
            .with(|conn| expire_in(conn, &approval.id, "timeout"))
            .unwrap()
            .unwrap();
        assert_eq!(expired.status, "expired");
        assert!(
            db.with(|conn| expire_in(conn, &approval.id, "again"))
                .unwrap()
                .is_none()
        );
    }
}
