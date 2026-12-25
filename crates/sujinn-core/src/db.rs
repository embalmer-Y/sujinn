use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension};

use crate::{CoreError, Result};

/// 版本化迁移。每一项是（版本号，SQL）。只追加，不改已发布的项。
const MIGRATIONS: &[(i64, &str)] = &[
    (
        1,
        r#"
        CREATE TABLE events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            kind TEXT NOT NULL,
            task_id TEXT,
            subtask_id TEXT,
            data TEXT NOT NULL
        );
        CREATE INDEX events_kind ON events(kind, id);
        CREATE TABLE messages (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            role TEXT NOT NULL,
            content TEXT NOT NULL,
            meta TEXT
        );
        CREATE TABLE settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL,
            updated_by TEXT NOT NULL
        );
        CREATE TABLE audit (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            ts INTEGER NOT NULL,
            actor TEXT NOT NULL,
            action TEXT NOT NULL,
            target TEXT,
            before TEXT,
            after TEXT
        );
        "#,
    ),
    (
        2,
        r#"
        CREATE TABLE devices (
            id TEXT PRIMARY KEY,
            label TEXT,
            token_hash TEXT NOT NULL UNIQUE,
            created_at INTEGER NOT NULL,
            last_seen_at INTEGER,
            revoked_at INTEGER,
            credential_revision INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE pairing_offers (
            id TEXT PRIMARY KEY,
            ticket_hash TEXT NOT NULL UNIQUE,
            device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL,
            exchanged_at INTEGER,
            retired_at INTEGER
        );
        "#,
    ),
    (
        3,
        r#"
        CREATE TABLE idem_keys (
            key TEXT PRIMARY KEY,
            created_at INTEGER NOT NULL,
            result TEXT NOT NULL
        );
        "#,
    ),
    (
        4,
        r#"
        CREATE TABLE bots (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            role TEXT NOT NULL,
            description TEXT,
            prompt TEXT NOT NULL,
            backend TEXT NOT NULL,
            model TEXT,
            reasoning_effort TEXT,
            permission TEXT NOT NULL,
            status TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            last_used_at INTEGER
        );
        CREATE TABLE tasks (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            goal TEXT NOT NULL,
            spec TEXT NOT NULL,
            complexity TEXT,
            status TEXT NOT NULL,
            cwd TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE TABLE subtasks (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
            idx INTEGER NOT NULL,
            title TEXT NOT NULL,
            description TEXT NOT NULL,
            acceptance TEXT NOT NULL,
            bot_id TEXT NOT NULL REFERENCES bots(id),
            kind TEXT NOT NULL,
            depends_on TEXT NOT NULL DEFAULT '[]',
            status TEXT NOT NULL,
            result TEXT,
            note TEXT,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE INDEX subtasks_task ON subtasks(task_id, idx);
        CREATE TABLE attempts (
            id TEXT PRIMARY KEY,
            subtask_id TEXT NOT NULL REFERENCES subtasks(id) ON DELETE CASCADE,
            bot_id TEXT NOT NULL,
            session_id TEXT,
            status TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            ended_at INTEGER,
            final_text TEXT,
            error TEXT
        );
        CREATE INDEX attempts_subtask ON attempts(subtask_id, started_at);
        "#,
    ),
    (
        5,
        r#"
        ALTER TABLE subtasks ADD COLUMN retry_base_rowid INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE subtasks ADD COLUMN last_error TEXT;
        "#,
    ),
    (
        6,
        r#"
        CREATE TABLE projects (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            path TEXT NOT NULL UNIQUE,
            kind TEXT NOT NULL,
            repo_root TEXT,
            base_ref TEXT,
            shared_dirs TEXT NOT NULL DEFAULT '[]',
            copy_files TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL
        );
        ALTER TABLE tasks ADD COLUMN project_id TEXT;
        ALTER TABLE tasks ADD COLUMN branch TEXT;
        ALTER TABLE tasks ADD COLUMN worktree_path TEXT;
        ALTER TABLE tasks ADD COLUMN base_ref TEXT;
        ALTER TABLE tasks ADD COLUMN base_commit TEXT;
        ALTER TABLE tasks ADD COLUMN base_branch TEXT;
        ALTER TABLE tasks ADD COLUMN merged_at INTEGER;
        ALTER TABLE tasks ADD COLUMN merge_error TEXT;
        ALTER TABLE tasks ADD COLUMN branch_deleted_at INTEGER;
        CREATE INDEX tasks_project ON tasks(project_id);
        "#,
    ),
    (
        7,
        r#"
        CREATE TABLE memory_semantic (
            key TEXT PRIMARY KEY,
            value_json TEXT NOT NULL,
            confidence REAL NOT NULL DEFAULT 0.5,
            source TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            updated_at INTEGER NOT NULL,
            embedding BLOB,
            is_deleted INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX memory_semantic_updated ON memory_semantic(updated_at);
        CREATE TABLE memory_episodic (
            id TEXT PRIMARY KEY,
            text TEXT NOT NULL,
            embedding BLOB,
            tags TEXT NOT NULL DEFAULT '[]',
            importance REAL NOT NULL DEFAULT 0.5,
            created_at INTEGER NOT NULL,
            last_accessed_at INTEGER,
            source TEXT,
            is_deleted INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX memory_episodic_created ON memory_episodic(created_at);
        CREATE TABLE memory_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );
        CREATE VIRTUAL TABLE memory_fts USING fts5(
            kind UNINDEXED,
            ref_id UNINDEXED,
            content,
            tokenize = 'unicode61'
        );
        "#,
    ),
    (
        8,
        r#"
        CREATE TABLE approvals (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            status TEXT NOT NULL,
            title TEXT NOT NULL,
            detail TEXT,
            task_id TEXT,
            subtask_id TEXT,
            payload TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            resolved_at INTEGER,
            resolved_by TEXT,
            decision TEXT,
            reason TEXT
        );
        CREATE INDEX approvals_status ON approvals(status, created_at);
        ALTER TABLE attempts ADD COLUMN tokens INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE subtasks ADD COLUMN step_approved INTEGER NOT NULL DEFAULT 0;
        "#,
    ),
];

/// SQLite 封装。一个连接加一把锁：查询都很小，够用；写操作由调用方串行化。
pub struct Db {
    conn: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        make_private(path);
        Self::setup(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::setup(conn)
    }

    fn setup(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(Duration::from_millis(5000))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    /// 在持锁的连接上执行一段同步代码。闭包里不要跨 await。
    pub fn with<R>(&self, f: impl FnOnce(&Connection) -> Result<R>) -> Result<R> {
        self.try_with(f)
    }

    /// 同 `with`，但允许调用方自己的错误类型。
    pub fn try_with<R, E>(
        &self,
        f: impl FnOnce(&Connection) -> std::result::Result<R, E>,
    ) -> std::result::Result<R, E>
    where
        E: From<CoreError>,
    {
        let guard = self
            .conn
            .lock()
            .map_err(|_| CoreError::Invalid("database mutex poisoned".into()))?;
        f(&guard)
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.with(|conn| {
            Ok(conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0))
        })
    }

    fn migrate(&self) -> Result<()> {
        self.with(|conn| {
            conn.execute_batch(
                "CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);",
            )?;
            let current: i64 = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = 'schema_version'",
                    [],
                    |row| row.get::<_, String>(0),
                )
                .optional()?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            for (version, sql) in MIGRATIONS {
                if *version <= current {
                    continue;
                }
                conn.execute_batch(&format!(
                    "BEGIN IMMEDIATE; {sql} INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', '{version}'); COMMIT;"
                ))?;
            }
            Ok(())
        })
    }
}

/// 数据库文件只给 owner 读写：里面有聊天记录和记忆。
#[cfg(unix)]
fn make_private(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn make_private(_path: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrations_are_idempotent() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sujinn.db");
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 8);
        drop(db);
        let db = Db::open(&path).unwrap();
        assert_eq!(db.schema_version().unwrap(), 8);
        let tables: i64 = db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name IN ('events','messages','settings','audit','devices','pairing_offers','bots','tasks','subtasks','attempts','projects','memory_semantic','memory_episodic','memory_meta','memory_fts','approvals')",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(tables, 16);
    }

    #[test]
    fn wal_is_enabled_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("sujinn.db")).unwrap();
        let mode: String = db
            .with(|conn| Ok(conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sujinn.db");
        Db::open(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
