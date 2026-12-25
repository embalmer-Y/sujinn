use std::sync::{Arc, Mutex};

use rusqlite::{Connection, Transaction, params};
use serde_json::Value;
use sujinn_proto::Event;
use tokio::sync::broadcast;

use crate::{CoreError, Db, Result, now_ms};

/// 一个事务里追加的事件批次。事件随事务一起提交，提交后才广播。
pub struct Tx<'a> {
    tx: Transaction<'a>,
    events: Vec<Event>,
}

impl<'a> Tx<'a> {
    /// 事务里的连接，给调用方写自己的表用。
    pub fn conn(&self) -> &Connection {
        &self.tx
    }

    /// 在事务里追加一条事件。
    pub fn append(&mut self, kind: &str, data: Value) -> Result<Event> {
        let ts = now_ms();
        self.tx.execute(
            "INSERT INTO events (ts, kind, task_id, subtask_id, data) VALUES (?1, ?2, NULL, NULL, ?3)",
            params![ts, kind, serde_json::to_string(&data)?],
        )?;
        let event = Event {
            id: self.tx.last_insert_rowid(),
            ts,
            k: kind.to_string(),
            d: data,
            task_id: None,
            subtask_id: None,
        };
        self.events.push(event.clone());
        Ok(event)
    }
}

/// 事件日志：先落库（拿到自增序号），再广播给订阅者。
///
/// 写入由一把锁串行化，所以广播顺序与序号顺序一致。
pub struct EventLog {
    db: Arc<Db>,
    tx: broadcast::Sender<Event>,
    write_lock: Mutex<()>,
}

impl EventLog {
    pub fn new(db: Arc<Db>) -> Self {
        let (tx, _) = broadcast::channel(4096);
        Self {
            db,
            tx,
            write_lock: Mutex::new(()),
        }
    }

    pub fn append(&self, kind: &str, data: Value) -> Result<Event> {
        self.append_full(kind, None, None, data)
    }

    pub fn append_full(
        &self,
        kind: &str,
        task_id: Option<&str>,
        subtask_id: Option<&str>,
        data: Value,
    ) -> Result<Event> {
        let _guard = self
            .write_lock
            .lock()
            .map_err(|_| CoreError::Invalid("event lock poisoned".into()))?;
        let ts = now_ms();
        let id = self.db.with(|conn| {
            conn.execute(
                "INSERT INTO events (ts, kind, task_id, subtask_id, data) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![ts, kind, task_id, subtask_id, serde_json::to_string(&data)?],
            )?;
            Ok(conn.last_insert_rowid())
        })?;
        let event = Event {
            id,
            ts,
            k: kind.to_string(),
            d: data,
            task_id: task_id.map(str::to_string),
            subtask_id: subtask_id.map(str::to_string),
        };
        // 没有订阅者时 send 返回错误，这是正常情况。
        let _ = self.tx.send(event.clone());
        Ok(event)
    }

    /// 在一个事务里写数据并追加事件。提交后才广播，客户端不会看到没提交的事件，
    /// 也不会出现"表里有、事件流里没有"的中间状态。
    pub fn transact<R>(&self, f: impl FnOnce(&mut Tx<'_>) -> Result<R>) -> Result<R> {
        let _guard = self
            .write_lock
            .lock()
            .map_err(|_| CoreError::Invalid("event lock poisoned".into()))?;
        let (result, events) = self.db.with(|conn| {
            let mut tx = Tx {
                tx: conn.unchecked_transaction()?,
                events: Vec::new(),
            };
            let result = f(&mut tx)?;
            let Tx { tx, events } = tx;
            tx.commit()?;
            Ok((result, events))
        })?;
        for event in &events {
            let _ = self.tx.send(event.clone());
        }
        Ok(result)
    }

    /// 序号在 `(after, up_to]` 之间的事件，按序号升序。
    pub fn since(&self, after: i64, up_to: i64, limit: usize) -> Result<Vec<Event>> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, ts, kind, task_id, subtask_id, data FROM events WHERE id > ?1 AND id <= ?2 ORDER BY id ASC LIMIT ?3",
            )?;
            let rows = stmt.query_map(rusqlite::params![after, up_to, limit as i64], |row| {
                let data: String = row.get(5)?;
                Ok(Event {
                    id: row.get(0)?,
                    ts: row.get(1)?,
                    k: row.get(2)?,
                    task_id: row.get(3)?,
                    subtask_id: row.get(4)?,
                    d: serde_json::from_str(&data).unwrap_or(Value::Null),
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn last_id(&self) -> Result<i64> {
        self.db.with(|conn| {
            Ok(
                conn.query_row("SELECT COALESCE(MAX(id), 0) FROM events", [], |row| {
                    row.get(0)
                })?,
            )
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.tx.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log() -> EventLog {
        EventLog::new(Arc::new(Db::open_in_memory().unwrap()))
    }

    #[test]
    fn ids_increase_and_since_returns_the_gap() {
        let log = log();
        let a = log.append("a", serde_json::json!({ "n": 1 })).unwrap();
        let b = log.append("b", serde_json::json!({ "n": 2 })).unwrap();
        let c = log.append("c", serde_json::json!({ "n": 3 })).unwrap();
        assert_eq!((a.id, b.id, c.id), (1, 2, 3));
        assert_eq!(log.last_id().unwrap(), 3);

        let gap = log.since(1, 3, 100).unwrap();
        assert_eq!(gap.iter().map(|e| e.id).collect::<Vec<_>>(), vec![2, 3]);
        assert_eq!(gap[1].k, "c");
        assert_eq!(gap[1].d, serde_json::json!({ "n": 3 }));

        assert!(log.since(3, 3, 100).unwrap().is_empty());
        assert!(log.since(0, 0, 100).unwrap().is_empty());
    }

    #[test]
    fn since_respects_the_limit() {
        let log = log();
        for n in 0..10 {
            log.append("n", serde_json::json!({ "n": n })).unwrap();
        }
        assert_eq!(log.since(0, 10, 4).unwrap().len(), 4);
    }

    #[test]
    fn subscribers_receive_events_in_order() {
        let log = log();
        let mut rx = log.subscribe();
        log.append("first", Value::Null).unwrap();
        log.append("second", Value::Null).unwrap();
        assert_eq!(rx.try_recv().unwrap().k, "first");
        assert_eq!(rx.try_recv().unwrap().k, "second");
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn task_and_subtask_ids_are_stored() {
        let log = log();
        let event = log
            .append_full("subtask.updated", Some("t1"), Some("s2"), Value::Null)
            .unwrap();
        let back = log.since(0, event.id, 1).unwrap().remove(0);
        assert_eq!(back.task_id.as_deref(), Some("t1"));
        assert_eq!(back.subtask_id.as_deref(), Some("s2"));
    }

    #[test]
    fn a_failed_transaction_writes_nothing() {
        let log = log();
        let mut rx = log.subscribe();
        let outcome: Result<()> = log.transact(|tx| {
            tx.append("first", Value::Null)?;
            Err(CoreError::Invalid("boom".into()))
        });
        assert!(outcome.is_err());
        assert_eq!(log.last_id().unwrap(), 0);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_committed_transaction_broadcasts_in_order() {
        let log = log();
        let mut rx = log.subscribe();
        let ids = log
            .transact(|tx| {
                let a = tx.append("a", Value::Null)?;
                let b = tx.append("b", Value::Null)?;
                Ok((a.id, b.id))
            })
            .unwrap();
        assert_eq!(ids, (1, 2));
        assert_eq!(rx.try_recv().unwrap().k, "a");
        assert_eq!(rx.try_recv().unwrap().k, "b");
        assert!(rx.try_recv().is_err());
    }
}
