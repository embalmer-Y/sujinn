//! 任务编排：Bot 注册表、任务与子任务、调度器，以及单个子任务的执行闭环。
//!
//! M4 的范围：在 M3 的调度、重试和暂停/恢复之上，给 git 仓库项目的每个任务建隔离 worktree
//! 和分支；任务完成后自动提交、可查看 diff，并由用户选择合并、保留分支或丢弃。
//! 审批闸门、预算和并行写者的子 worktree 在后面的里程碑。
//!
//! 关于唤醒：主 Bot 后端是 `stub` 时没有编排工具，也就不需要唤醒它。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};
use sujinn_adapters::{Adapters, McpServerConfig, Permission, WorkerEvent, WorkerRequest};
use sujinn_core::{CoreError, Db, EventLog, Paths, Secrets, now_ms, settings, workspace};
use sujinn_proto::RpcError;
use sujinn_proto::methods::*;
use tokio_util::sync::CancellationToken;

use crate::approval::Approvals;
use crate::lead::Lead;
use crate::rpc::{internal, memory_error, parse, to_value};
use crate::tokens::{MintedToken, TokenBroker};

const BOT_COLUMNS: &str = "id, name, role, description, prompt, backend, model, reasoning_effort, permission, status, created_at, last_used_at";
const TASK_COLUMNS: &str = "id, title, goal, spec, complexity, status, cwd, project_id, branch, worktree_path, base_ref, base_commit, base_branch, merged_at, merge_error, branch_deleted_at, created_at, updated_at";
const PROJECT_COLUMNS: &str =
    "id, name, path, kind, repo_root, base_ref, shared_dirs, copy_files, created_at, updated_at";
const SUBTASK_COLUMNS: &str = "id, task_id, idx, title, description, acceptance, bot_id, kind, depends_on, status, result, note, last_error, created_at, updated_at, step_approved";
/// 调度器检查的间隔。
const TICK: Duration = Duration::from_millis(150);
/// 默认同时运行的子任务数。
const DEFAULT_MAX_PARALLEL: usize = 3;
/// 默认每个子任务最多尝试几次（含第一次）。
const DEFAULT_MAX_ATTEMPTS: usize = 2;
const DEFAULT_MAX_BOTS: usize = 5;
const DEFAULT_MAX_SUBTASKS: usize = 12;
/// 合并后的分支保留几天再删。
const DEFAULT_CLEANUP_DAYS: usize = 7;
const DEFAULT_BRANCH_PREFIX: &str = "sujinn/";
/// 触发 worker 取消后等它收尾的时间。DSH 适配器在 10 秒后关掉进程组。
const CANCEL_GRACE: Duration = Duration::from_secs(15);
/// 唤醒主 Bot 时附带的输出长度上限。
const WAKE_OUTPUT_CHARS: usize = 2000;
/// `tasks.resume` 自动重试中断的子任务时附上的提示。
const RESUME_NOTE: &str = "任务恢复后自动重试。请先检查当前工作区的状态，再继续完成原任务。";
const RESTART_ERROR: &str = "the server restarted while this attempt was running";
const PAUSE_ERROR: &str = "任务已暂停，worker 被中断";
const CANCEL_ERROR: &str = "任务已取消";

#[derive(Debug, Clone, Copy)]
struct ComplexityRules {
    max_bots: usize,
    min_subtasks: usize,
    max_subtasks: usize,
}

fn complexity_rules(complexity: &str) -> Option<ComplexityRules> {
    Some(match complexity {
        "trivial" => ComplexityRules {
            max_bots: 1,
            min_subtasks: 1,
            max_subtasks: 1,
        },
        "simple" => ComplexityRules {
            max_bots: 1,
            min_subtasks: 1,
            max_subtasks: 2,
        },
        "moderate" => ComplexityRules {
            max_bots: 3,
            min_subtasks: 3,
            max_subtasks: 6,
        },
        "complex" => ComplexityRules {
            max_bots: 5,
            min_subtasks: 5,
            max_subtasks: 12,
        },
        _ => return None,
    })
}

fn short_id(id: &str) -> &str {
    &id[..id.len().min(8)]
}

fn directory_name(path: &std::path::Path) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("project")
        .chars()
        .take(128)
        .collect()
}

fn repo_path(project: &Project) -> std::path::PathBuf {
    std::path::PathBuf::from(project.repo_root.as_deref().unwrap_or(&project.path))
}

fn task_work_dir(task: &Task) -> String {
    task.worktree_path
        .clone()
        .unwrap_or_else(|| task.cwd.clone())
}

fn invalid(message: impl Into<String>) -> RpcError {
    RpcError::new("invalid_params", message)
}

fn not_found(message: impl Into<String>) -> RpcError {
    RpcError::new("not_found", message)
}

fn core_err(error: CoreError) -> RpcError {
    match error {
        CoreError::Invalid(message) => invalid(message),
        CoreError::NotFound(message) => not_found(message),
        other => internal(other),
    }
}

fn bot_from_row(row: &Row<'_>) -> rusqlite::Result<Bot> {
    Ok(Bot {
        id: row.get(0)?,
        name: row.get(1)?,
        role: row.get(2)?,
        description: row.get(3)?,
        prompt: row.get(4)?,
        backend: row.get(5)?,
        model: row.get(6)?,
        reasoning_effort: row.get(7)?,
        permission: row.get(8)?,
        status: row.get(9)?,
        created_at: row.get(10)?,
        last_used_at: row.get(11)?,
    })
}

fn task_from_row(row: &Row<'_>) -> rusqlite::Result<Task> {
    let spec: String = row.get(3)?;
    Ok(Task {
        id: row.get(0)?,
        title: row.get(1)?,
        goal: row.get(2)?,
        spec: Some(spec),
        complexity: row.get(4)?,
        status: row.get(5)?,
        cwd: row.get(6)?,
        project_id: row.get(7)?,
        branch: row.get(8)?,
        worktree_path: row.get(9)?,
        base_ref: row.get(10)?,
        base_commit: row.get(11)?,
        base_branch: row.get(12)?,
        merged_at: row.get(13)?,
        merge_error: row.get(14)?,
        branch_deleted_at: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
    })
}

fn project_from_row(row: &Row<'_>) -> rusqlite::Result<Project> {
    let shared: String = row.get(6)?;
    let copies: String = row.get(7)?;
    Ok(Project {
        id: row.get(0)?,
        name: row.get(1)?,
        path: row.get(2)?,
        kind: row.get(3)?,
        repo_root: row.get(4)?,
        base_ref: row.get(5)?,
        shared_dirs: serde_json::from_str(&shared).unwrap_or_default(),
        copy_files: serde_json::from_str(&copies).unwrap_or_default(),
        created_at: row.get(8)?,
        updated_at: row.get(9)?,
    })
}

fn subtask_from_row(row: &Row<'_>) -> rusqlite::Result<Subtask> {
    let depends_on: String = row.get(8)?;
    Ok(Subtask {
        id: row.get(0)?,
        task_id: row.get(1)?,
        idx: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        acceptance: row.get(5)?,
        bot_id: row.get(6)?,
        kind: row.get(7)?,
        depends_on: serde_json::from_str(&depends_on).unwrap_or_default(),
        status: row.get(9)?,
        result: row.get(10)?,
        note: row.get(11)?,
        last_error: row.get(12)?,
        created_at: row.get(13)?,
        updated_at: row.get(14)?,
    })
}

fn fetch_bot(conn: &Connection, id: &str) -> sujinn_core::Result<Option<Bot>> {
    Ok(conn
        .query_row(
            &format!("SELECT {BOT_COLUMNS} FROM bots WHERE id = ?1"),
            params![id],
            bot_from_row,
        )
        .optional()?)
}

fn fetch_task(conn: &Connection, id: &str) -> sujinn_core::Result<Option<Task>> {
    Ok(conn
        .query_row(
            &format!("SELECT {TASK_COLUMNS} FROM tasks WHERE id = ?1"),
            params![id],
            task_from_row,
        )
        .optional()?)
}

fn fetch_project(conn: &Connection, id: &str) -> sujinn_core::Result<Option<Project>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            params![id],
            project_from_row,
        )
        .optional()?)
}

fn fetch_project_by_path(conn: &Connection, path: &str) -> sujinn_core::Result<Option<Project>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE path = ?1"),
            params![path],
            project_from_row,
        )
        .optional()?)
}

fn list_projects(conn: &Connection) -> sujinn_core::Result<Vec<Project>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY created_at ASC"
    ))?;
    let rows = stmt.query_map([], project_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

/// 已登记项目中包含 `path` 的那个（最长路径优先）。
fn project_for_path(conn: &Connection, path: &str) -> sujinn_core::Result<Option<Project>> {
    let path = std::path::Path::new(path);
    Ok(list_projects(conn)?
        .into_iter()
        .filter(|project| path.starts_with(std::path::Path::new(&project.path)))
        .max_by_key(|project| std::path::Path::new(&project.path).components().count()))
}

fn fetch_subtask(conn: &Connection, id: &str) -> sujinn_core::Result<Option<Subtask>> {
    Ok(conn
        .query_row(
            &format!("SELECT {SUBTASK_COLUMNS} FROM subtasks WHERE id = ?1"),
            params![id],
            subtask_from_row,
        )
        .optional()?)
}

fn list_subtasks(conn: &Connection, task_id: &str) -> sujinn_core::Result<Vec<Subtask>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SUBTASK_COLUMNS} FROM subtasks WHERE task_id = ?1 ORDER BY idx ASC"
    ))?;
    let rows = stmt.query_map(params![task_id], subtask_from_row)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn fetch_detail(conn: &Connection, task_id: &str) -> sujinn_core::Result<Option<TaskDetail>> {
    let Some(task) = fetch_task(conn, task_id)? else {
        return Ok(None);
    };
    let subtasks = list_subtasks(conn, task_id)?;
    Ok(Some(TaskDetail { task, subtasks }))
}

/// 校验一份计划：复杂度规模、Bot、kind 和依赖下标。
///
/// `kept_bots` 是重规划时已完成的子任务引用的 Bot；它们算进规模，但不用再校验状态。
/// 返回新子任务按顺序推断好的 kind。
fn validate_plan(
    conn: &Connection,
    complexity: Option<&str>,
    subtasks: &[SubtaskSpec],
    kept_bots: &[String],
    max_bots_setting: usize,
    max_subtasks_setting: usize,
) -> sujinn_core::Result<Vec<String>> {
    let total = subtasks.len() + kept_bots.len();
    let (max_bots, min_subtasks, max_subtasks) = match complexity {
        Some(complexity) => {
            let Some(rules) = complexity_rules(complexity) else {
                return Err(CoreError::Invalid(
                    "complexity must be trivial, simple, moderate or complex".to_string(),
                ));
            };
            (
                rules.max_bots.min(max_bots_setting),
                rules.min_subtasks,
                rules.max_subtasks.min(max_subtasks_setting),
            )
        }
        // 旧客户端没有 complexity：只按全局硬上限校验。
        None => (max_bots_setting, 1, max_subtasks_setting),
    };
    if total < min_subtasks || total > max_subtasks {
        let message = match complexity {
            Some(complexity) => format!(
                "complexity={complexity} allows {min_subtasks}–{max_subtasks} subtasks in total; the plan has {total}"
            ),
            None => format!(
                "the plan must have {min_subtasks}–{max_subtasks} subtasks in total; it has {total}"
            ),
        };
        return Err(CoreError::Invalid(message));
    }
    let mut bots: HashMap<String, Bot> = HashMap::new();
    let mut used: HashSet<String> = kept_bots.iter().cloned().collect();
    let mut kinds = Vec::with_capacity(subtasks.len());
    for (idx, item) in subtasks.iter().enumerate() {
        if item.title.trim().is_empty()
            || item.description.trim().is_empty()
            || item.acceptance.trim().is_empty()
        {
            return Err(CoreError::Invalid(format!(
                "subtask {idx}: title, description and acceptance must not be empty"
            )));
        }
        let bot = match bots.get(&item.bot_id) {
            Some(bot) => bot.clone(),
            None => {
                let bot = fetch_bot(conn, &item.bot_id)?.ok_or_else(|| {
                    CoreError::Invalid(format!("subtask {idx}: unknown bot {}", item.bot_id))
                })?;
                bots.insert(item.bot_id.clone(), bot.clone());
                bot
            }
        };
        if bot.status != "active" {
            return Err(CoreError::Invalid(format!(
                "subtask {idx}: bot 「{}」 is archived",
                bot.name
            )));
        }
        let kind = item.kind.clone().unwrap_or_else(|| {
            if bot.permission == "write" {
                "write".to_string()
            } else {
                "read".to_string()
            }
        });
        if kind != "write" && kind != "read" {
            return Err(CoreError::Invalid(format!(
                "subtask {idx}: kind must be write or read"
            )));
        }
        if kind == "write" && bot.permission != "write" {
            return Err(CoreError::Invalid(format!(
                "subtask {idx}: bot 「{}」 is read-only but the subtask is kind=write",
                bot.name
            )));
        }
        for dep in &item.depends_on {
            if *dep >= idx {
                return Err(CoreError::Invalid(format!(
                    "subtask {idx}: depends_on must refer to an earlier subtask index"
                )));
            }
        }
        used.insert(bot.id.clone());
        kinds.push(kind);
    }
    if used.len() > max_bots {
        let message = match complexity {
            Some(complexity) => format!(
                "complexity={complexity} allows at most {max_bots} bots per task; the plan uses {}",
                used.len()
            ),
            None => format!(
                "the plan uses {} bots; the limit for a task is {max_bots}",
                used.len()
            ),
        };
        return Err(CoreError::Invalid(message));
    }
    Ok(kinds)
}

fn normalize_project_paths(
    repo: Option<&std::path::Path>,
    values: &[String],
    field: &str,
) -> sujinn_core::Result<Vec<String>> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let rel = workspace::normalize_relative_path(value)?;
        let Some(repo) = repo else {
            return Err(CoreError::Invalid(format!(
                "{field} is only supported for git projects"
            )));
        };
        let check = if field == "shared_dirs" {
            format!("{rel}/")
        } else {
            rel.clone()
        };
        if !workspace::is_ignored(repo, &check)? {
            return Err(CoreError::Invalid(format!(
                "{field} path `{rel}` must be ignored by git"
            )));
        }
        if !out.contains(&rel) {
            out.push(rel);
        }
    }
    Ok(out)
}

/// 服务端里的编排器。
pub struct Orchestrator {
    paths: Paths,
    db: Arc<Db>,
    events: Arc<EventLog>,
    adapters: Arc<Adapters>,
    lead: Arc<Lead>,
    /// 正在执行的子任务，用来在暂停/取消时给它们发取消信号。
    runs: Arc<Mutex<HashMap<String, RunEntry>>>,
    /// 六层记忆；worker 启动时注入。
    memory: Arc<sujinn_core::memory::Memory>,
    /// 审批。
    approvals: Arc<Approvals>,
    /// 文件密钥；启动 DSH 子进程时注入。
    secrets: Arc<Secrets>,
    /// 上次提醒预算超限的时间，避免每个 tick 都发通知。
    budget_warned_at: Mutex<Option<Instant>>,
    /// 本地任务令牌代理（R1 开发网关）；未配置时保持旧的开发/eval 路径。
    token_broker: Option<Arc<TokenBroker>>,
}

struct RunEntry {
    task_id: String,
    cancel: CancellationToken,
    progress: Arc<Mutex<RunProgress>>,
}

struct RunProgress {
    last: Instant,
    warned: bool,
    stalled: bool,
}

struct MergeExecution {
    detail: TaskDetail,
    branch: Option<String>,
    merged: bool,
    message: Option<String>,
}

struct GitTaskSetup {
    branch: String,
    worktree: std::path::PathBuf,
    base_ref: Option<String>,
    base_commit: String,
    base_branch: Option<String>,
}

/// 离开作用域时把自己从运行表里删掉。
struct RunGuard {
    runs: Arc<Mutex<HashMap<String, RunEntry>>>,
    subtask_id: String,
}

impl RunGuard {
    fn register(
        runs: Arc<Mutex<HashMap<String, RunEntry>>>,
        subtask_id: &str,
        task_id: &str,
        cancel: CancellationToken,
    ) -> (Self, Arc<Mutex<RunProgress>>) {
        let progress = Arc::new(Mutex::new(RunProgress {
            last: Instant::now(),
            warned: false,
            stalled: false,
        }));
        runs.lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                subtask_id.to_string(),
                RunEntry {
                    task_id: task_id.to_string(),
                    cancel,
                    progress: progress.clone(),
                },
            );
        (
            Self {
                runs,
                subtask_id: subtask_id.to_string(),
            },
            progress,
        )
    }
}

impl Drop for RunGuard {
    fn drop(&mut self) {
        self.runs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(&self.subtask_id);
    }
}

impl Orchestrator {
    /// 创建编排器并启动调度循环。
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        paths: Paths,
        db: Arc<Db>,
        events: Arc<EventLog>,
        adapters: Arc<Adapters>,
        lead: Arc<Lead>,
        memory: Arc<sujinn_core::memory::Memory>,
        approvals: Arc<Approvals>,
        secrets: Arc<Secrets>,
    ) -> Arc<Self> {
        let orchestrator = Arc::new(Self {
            paths,
            db,
            events,
            adapters,
            lead,
            runs: Arc::new(Mutex::new(HashMap::new())),
            memory,
            approvals,
            secrets,
            budget_warned_at: Mutex::new(None),
            token_broker: TokenBroker::from_env().map(Arc::new),
        });
        if let Err(error) = orchestrator.recover_interrupted() {
            tracing::error!("cannot recover interrupted subtasks: {error}");
        }
        orchestrator.cleanup_merged_branches();
        let sweeper = orchestrator.clone();
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(6 * 3600));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            loop {
                interval.tick().await;
                sweeper.cleanup_merged_branches();
            }
        });
        let scheduler = orchestrator.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(TICK);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticker.tick().await;
                scheduler.tick().await;
            }
        });
        orchestrator
    }

    // ── RPC：Bot ────────────────────────────────────────────────────

    pub fn bots_list(&self) -> Result<Value, RpcError> {
        let bots = self
            .db
            .with(|conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {BOT_COLUMNS} FROM bots ORDER BY created_at ASC"
                ))?;
                let rows = stmt.query_map([], bot_from_row)?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                Ok(out)
            })
            .map_err(core_err)?;
        to_value(BotListResult { bots })
    }

    pub fn bots_create(&self, params: Value) -> Result<Value, RpcError> {
        let params: BotCreateParams = parse(params)?;
        let name = params.name.trim().to_string();
        let role = params.role.trim().to_string();
        let prompt = params.prompt.trim().to_string();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(invalid("name must be 1–64 characters"));
        }
        if role.is_empty() {
            return Err(invalid("role is empty"));
        }
        if prompt.is_empty() {
            return Err(invalid("prompt is empty"));
        }
        let backend = params.backend.unwrap_or_else(|| {
            settings::effective(&self.db, "worker.default_backend")
                .ok()
                .flatten()
                .filter(|backend| !backend.trim().is_empty())
                .unwrap_or_else(|| "dsh".to_string())
        });
        if self.adapters.get(&backend).is_none() {
            return Err(invalid(format!("unknown backend: {backend}")));
        }
        let permission = params.permission.unwrap_or_else(|| "write".to_string());
        if permission != "write" && permission != "read-only" {
            return Err(invalid("permission must be write or read-only"));
        }
        let id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        let bot = self
            .events
            .transact(|tx| {
                let taken: Option<String> = tx
                    .conn()
                    .query_row(
                        "SELECT id FROM bots WHERE name = ?1",
                        params![name],
                        |row| row.get(0),
                    )
                    .optional()?;
                if taken.is_some() {
                    return Err(CoreError::Invalid(
                        "a bot with this name already exists".to_string(),
                    ));
                }
                tx.conn().execute(
                    "INSERT INTO bots (id, name, role, description, prompt, backend, model, reasoning_effort, permission, status, created_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'active', ?10)",
                    params![
                        id,
                        name,
                        role,
                        params.description,
                        prompt,
                        backend,
                        params.model,
                        params.reasoning_effort,
                        permission,
                        now
                    ],
                )?;
                let bot = fetch_bot(tx.conn(), &id)?.expect("just inserted");
                tx.append(KIND_BOT_CREATED, json!({ "bot": bot }))?;
                Ok(bot)
            })
            .map_err(core_err)?;
        to_value(BotResult { bot })
    }

    pub fn bots_update(&self, params: Value) -> Result<Value, RpcError> {
        let params: BotUpdateParams = parse(params)?;
        if let Some(backend) = &params.backend
            && self.adapters.get(backend).is_none()
        {
            return Err(invalid(format!("unknown backend: {backend}")));
        }
        if let Some(permission) = &params.permission
            && permission != "write"
            && permission != "read-only"
        {
            return Err(invalid("permission must be write or read-only"));
        }
        let bot = self
            .events
            .transact(|tx| {
                let current = fetch_bot(tx.conn(), &params.bot_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no bot {}", params.bot_id)))?;
                let name = params.name.clone().unwrap_or(current.name);
                if let Some(other) = tx
                    .conn()
                    .query_row(
                        "SELECT id FROM bots WHERE name = ?1 AND id != ?2",
                        params![name, params.bot_id],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?
                {
                    let _ = other;
                    return Err(CoreError::Invalid(
                        "a bot with this name already exists".to_string(),
                    ));
                }
                tx.conn().execute(
                    "UPDATE bots SET name = ?1, role = ?2, description = ?3, prompt = ?4, backend = ?5, model = ?6, reasoning_effort = ?7, permission = ?8 WHERE id = ?9",
                    params![
                        name,
                        params.role.unwrap_or(current.role),
                        params.description.or(current.description),
                        params.prompt.unwrap_or(current.prompt),
                        params.backend.unwrap_or(current.backend),
                        params.model.or(current.model),
                        params.reasoning_effort.or(current.reasoning_effort),
                        params.permission.unwrap_or(current.permission),
                        params.bot_id
                    ],
                )?;
                let bot = fetch_bot(tx.conn(), &params.bot_id)?.expect("just updated");
                tx.append(KIND_BOT_UPDATED, json!({ "bot": bot }))?;
                Ok(bot)
            })
            .map_err(core_err)?;
        to_value(BotResult { bot })
    }

    pub fn bots_archive(&self, params: Value) -> Result<Value, RpcError> {
        let params: BotArchiveParams = parse(params)?;
        let now = now_ms();
        let bot = self
            .events
            .transact(|tx| {
                fetch_bot(tx.conn(), &params.bot_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no bot {}", params.bot_id)))?;
                tx.conn().execute(
                    "UPDATE bots SET status = 'archived' WHERE id = ?1",
                    params![params.bot_id],
                )?;
                let _ = now;
                let bot = fetch_bot(tx.conn(), &params.bot_id)?.expect("just archived");
                tx.append(KIND_BOT_UPDATED, json!({ "bot": bot }))?;
                Ok(bot)
            })
            .map_err(core_err)?;
        to_value(BotResult { bot })
    }

    // ── RPC：项目 ───────────────────────────────────────────────────

    pub fn projects_list(&self) -> Result<Value, RpcError> {
        let projects = self.db.with(list_projects).map_err(core_err)?;
        to_value(ProjectListResult { projects })
    }

    pub fn projects_add(&self, params: Value) -> Result<Value, RpcError> {
        let params: ProjectAddParams = parse(params)?;
        let raw = params.path.trim();
        if raw.is_empty() {
            return Err(invalid("path is empty"));
        }
        let canonical = std::path::PathBuf::from(raw)
            .canonicalize()
            .map_err(|error| invalid(format!("path does not exist: {error}")))?;
        if !canonical.is_dir() {
            return Err(invalid("path must be an existing directory"));
        }
        let (kind, project_path, repo_root) =
            match workspace::git_toplevel(&canonical).map_err(core_err)? {
                Some(root) => ("git", root.clone(), Some(root)),
                None => ("folder", canonical, None),
            };
        let repo_root = repo_root.map(|root| root.display().to_string());
        let path_text = project_path.display().to_string();
        let supplied_name = params
            .name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string);
        if supplied_name
            .as_deref()
            .is_some_and(|name| name.chars().count() > 128)
        {
            return Err(invalid("name is too long (max 128 characters)"));
        }
        let default_name = project_path
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("project")
            .to_string();
        let now = now_ms();
        let project = self
            .db
            .with(|conn| {
                if let Some(existing) = fetch_project_by_path(conn, &path_text)? {
                    let name = supplied_name
                        .clone()
                        .unwrap_or_else(|| existing.name.clone());
                    // 以前按普通文件夹登记的目录后来变成了 git 仓库：顺手升级。
                    if existing.name != name
                        || existing.kind != kind
                        || existing.repo_root != repo_root
                    {
                        conn.execute(
                            "UPDATE projects SET name = ?1, kind = ?2, repo_root = ?3, updated_at = ?4 WHERE id = ?5",
                            params![
                                name,
                                kind,
                                repo_root,
                                now,
                                existing.id
                            ],
                        )?;
                    }
                    return fetch_project(conn, &existing.id)?
                        .ok_or_else(|| CoreError::NotFound("project vanished".to_string()));
                }
                let id = uuid::Uuid::new_v4().to_string();
                let name = supplied_name.clone().unwrap_or(default_name);
                conn.execute(
                    "INSERT INTO projects (id, name, path, kind, repo_root, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![
                        id,
                        name,
                        path_text,
                        kind,
                        repo_root,
                        now
                    ],
                )?;
                fetch_project(conn, &id)?
                    .ok_or_else(|| CoreError::NotFound("project vanished".to_string()))
            })
            .map_err(core_err)?;
        to_value(ProjectResult { project })
    }

    pub fn projects_configure(&self, params: Value) -> Result<Value, RpcError> {
        let params: ProjectConfigureParams = parse(params)?;
        if params.name.is_none()
            && params.base_ref.is_none()
            && params.shared_dirs.is_none()
            && params.copy_files.is_none()
        {
            return Err(invalid(
                "nothing to configure: give name, base_ref, shared_dirs or copy_files",
            ));
        }
        let now = now_ms();
        let project = self
            .db
            .with(|conn| {
                let current = fetch_project(conn, &params.project_id)?.ok_or_else(|| {
                    CoreError::NotFound(format!("no project {}", params.project_id))
                })?;
                let mut name = current.name.clone();
                if let Some(value) = &params.name {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        return Err(CoreError::Invalid("name is empty".to_string()));
                    }
                    if trimmed.chars().count() > 128 {
                        return Err(CoreError::Invalid(
                            "name is too long (max 128 characters)".to_string(),
                        ));
                    }
                    name = trimmed.to_string();
                }
                let repo = current
                    .repo_root
                    .as_deref()
                    .map(std::path::PathBuf::from)
                    .or_else(|| {
                        (current.kind == "git")
                            .then(|| std::path::PathBuf::from(&current.path))
                    });
                let mut base_ref = current.base_ref.clone();
                if let Some(value) = &params.base_ref {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        base_ref = None;
                    } else {
                        let Some(repo) = &repo else {
                            return Err(CoreError::Invalid(
                                "base_ref is only supported for git projects".to_string(),
                            ));
                        };
                        workspace::resolve_commit(repo, trimmed)?;
                        base_ref = Some(trimmed.to_string());
                    }
                }
                let mut shared_dirs = current.shared_dirs.clone();
                if let Some(values) = &params.shared_dirs {
                    shared_dirs = normalize_project_paths(repo.as_deref(), values, "shared_dirs")?;
                }
                let mut copy_files = current.copy_files.clone();
                if let Some(values) = &params.copy_files {
                    copy_files = normalize_project_paths(repo.as_deref(), values, "copy_files")?;
                }
                conn.execute(
                    "UPDATE projects SET name = ?1, base_ref = ?2, shared_dirs = ?3, copy_files = ?4, updated_at = ?5 WHERE id = ?6",
                    params![
                        name,
                        base_ref,
                        serde_json::to_string(&shared_dirs)?,
                        serde_json::to_string(&copy_files)?,
                        now,
                        current.id
                    ],
                )?;
                fetch_project(conn, &current.id)?
                    .ok_or_else(|| CoreError::NotFound("project vanished".to_string()))
            })
            .map_err(core_err)?;
        to_value(ProjectResult { project })
    }

    // ── RPC：任务与子任务 ───────────────────────────────────────────

    fn worktree_root(&self) -> std::path::PathBuf {
        let configured = sujinn_core::settings::get(&self.db, "workspace.worktree_root")
            .ok()
            .flatten();
        match configured {
            Some(value) if !value.trim().is_empty() => {
                let path = std::path::PathBuf::from(value.trim());
                if path.is_absolute() {
                    path
                } else {
                    self.paths.home.join(path)
                }
            }
            _ => self.paths.home.join("worktrees"),
        }
    }

    fn branch_prefix(&self) -> String {
        let configured = sujinn_core::settings::get(&self.db, "workspace.branch_prefix")
            .ok()
            .flatten();
        let prefix = configured
            .as_deref()
            .map(str::trim)
            .filter(|prefix| !prefix.is_empty())
            .unwrap_or(DEFAULT_BRANCH_PREFIX);
        if prefix.ends_with('/') {
            prefix.to_string()
        } else {
            format!("{prefix}/")
        }
    }

    fn branch_name(&self, task_id: &str, title: &str) -> String {
        format!(
            "{}{}-{}",
            self.branch_prefix(),
            workspace::slugify(title, "task"),
            short_id(task_id)
        )
    }

    fn worktree_path_for(
        &self,
        project: &Project,
        task_id: &str,
        title: &str,
    ) -> std::path::PathBuf {
        let project_dir = format!(
            "{}-{}",
            workspace::slugify(&project.name, "project"),
            short_id(&project.id)
        );
        let task_dir = format!(
            "{}-{}",
            workspace::slugify(title, "task"),
            short_id(task_id)
        );
        self.worktree_root().join(project_dir).join(task_dir)
    }

    fn create_project_row(
        &self,
        path: &str,
        name: &str,
        kind: &str,
        repo_root: Option<&str>,
    ) -> Result<Project, RpcError> {
        let now = now_ms();
        let name: String = name.chars().take(128).collect();
        self.db
            .with(|conn| {
                if let Some(existing) = fetch_project_by_path(conn, path)? {
                    return Ok(existing);
                }
                let id = uuid::Uuid::new_v4().to_string();
                conn.execute(
                    "INSERT OR IGNORE INTO projects (id, name, path, kind, repo_root, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![id, name, path, kind, repo_root, now],
                )?;
                fetch_project_by_path(conn, path)?
                    .ok_or_else(|| CoreError::NotFound("project vanished".to_string()))
            })
            .map_err(core_err)
    }

    fn resolve_project(
        &self,
        cwd: &std::path::Path,
        explicit: Option<&str>,
    ) -> Result<Project, RpcError> {
        if let Some(id) = explicit {
            let project = self
                .db
                .with(|conn| fetch_project(conn, id))
                .map_err(core_err)?
                .ok_or_else(|| invalid(format!("unknown project {id}")))?;
            if !cwd.starts_with(std::path::Path::new(&project.path)) {
                return Err(invalid("cwd is not inside the selected project"));
            }
            return Ok(project);
        }
        if let Some(root) = workspace::git_toplevel(cwd).map_err(core_err)? {
            let root_text = root.display().to_string();
            if let Some(project) = self
                .db
                .with(|conn| fetch_project_by_path(conn, &root_text))
                .map_err(core_err)?
            {
                if project.kind != "git" || project.repo_root.as_deref() != Some(root_text.as_str())
                {
                    let now = now_ms();
                    self.db
                        .with(|conn| {
                            conn.execute(
                                "UPDATE projects SET kind = 'git', repo_root = ?1, updated_at = ?2 WHERE id = ?3",
                                params![root_text, now, project.id],
                            )?;
                            Ok(())
                        })
                        .map_err(core_err)?;
                    return self
                        .db
                        .with(|conn| fetch_project(conn, &project.id))
                        .map_err(core_err)?
                        .ok_or_else(|| invalid("project vanished"));
                }
                return Ok(project);
            }
            let name = directory_name(&root);
            return self.create_project_row(&root_text, &name, "git", Some(&root_text));
        }
        let cwd_text = cwd.display().to_string();
        if let Some(project) = self
            .db
            .with(|conn| project_for_path(conn, &cwd_text))
            .map_err(core_err)?
        {
            return Ok(project);
        }
        let name = directory_name(cwd);
        self.create_project_row(&cwd_text, &name, "folder", None)
    }

    fn prepare_git_task(
        &self,
        project: &Project,
        task_id: &str,
        title: &str,
    ) -> Result<GitTaskSetup, RpcError> {
        let repo = repo_path(project);
        let configured_ref = project
            .base_ref
            .as_deref()
            .map(str::trim)
            .filter(|reference| !reference.is_empty());
        let (base_ref, base_commit, base_branch) = if let Some(reference) = configured_ref {
            let commit = workspace::resolve_commit(&repo, reference).map_err(core_err)?;
            let branch = workspace::local_branch(&repo, reference).map_err(core_err)?;
            (Some(reference.to_string()), commit, branch)
        } else {
            let commit = workspace::resolve_commit(&repo, "HEAD").map_err(core_err)?;
            let branch = workspace::current_branch(&repo).map_err(core_err)?;
            (
                branch.clone().or_else(|| Some("HEAD".to_string())),
                commit,
                branch,
            )
        };
        let branch = self.branch_name(task_id, title);
        let worktree = self.worktree_path_for(project, task_id, title);
        workspace::add_worktree(
            &repo,
            &worktree,
            &branch,
            &base_commit,
            &project.shared_dirs,
            &project.copy_files,
        )
        .map_err(core_err)?;
        Ok(GitTaskSetup {
            branch,
            worktree,
            base_ref,
            base_commit,
            base_branch,
        })
    }

    fn cleanup_git_setup(&self, project: &Project, setup: &GitTaskSetup) {
        let repo = repo_path(project);
        let _ = workspace::remove_worktree(&repo, &setup.worktree, true);
        let _ = workspace::delete_branch(&repo, &setup.branch, true);
    }

    fn sync_spec_to_worktree(
        &self,
        worktree: &std::path::Path,
        spec: &str,
    ) -> sujinn_core::Result<()> {
        let dir = worktree.join(".sujinn");
        std::fs::create_dir_all(&dir)?;
        let ignore = dir.join(".gitignore");
        std::fs::write(&ignore, "*\n")?;
        let path = dir.join("spec.md");
        std::fs::write(&path, spec)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&ignore, std::fs::Permissions::from_mode(0o600));
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }

    fn ensure_task_committed(&self, task: &Task) -> Result<Option<String>, RpcError> {
        let Some(worktree) = &task.worktree_path else {
            return Ok(None);
        };
        if let Some(branch) = &task.branch {
            let current =
                workspace::current_branch(std::path::Path::new(worktree)).map_err(core_err)?;
            if current.as_deref() != Some(branch.as_str()) {
                return Err(invalid(format!(
                    "the worktree is on {} but the task branch is `{branch}`",
                    current.as_deref().unwrap_or("a detached HEAD")
                )));
            }
        }
        let message = format!("sujinn: {} ({})", task.title, task.id);
        workspace::ensure_committed(std::path::Path::new(worktree), &message).map_err(core_err)
    }

    fn task_git_context(&self, task: &Task) -> Result<(Project, std::path::PathBuf), RpcError> {
        let project_id = task
            .project_id
            .as_deref()
            .ok_or_else(|| invalid("the task is not attached to a project"))?;
        let project = self
            .db
            .with(|conn| fetch_project(conn, project_id))
            .map_err(core_err)?
            .ok_or_else(|| invalid("the task's project no longer exists"))?;
        if project.kind != "git" {
            return Err(invalid("the task's project is not a git repository"));
        }
        let repo = repo_path(&project);
        Ok((project, repo))
    }

    fn task_has_running_work(&self, task_id: &str) -> Result<bool, RpcError> {
        if self.has_runs(task_id) {
            return Ok(true);
        }
        self.db
            .with(|conn| {
                let count: i64 = conn.query_row(
                    "SELECT count(*) FROM subtasks WHERE task_id = ?1 AND status = 'running'",
                    params![task_id],
                    |row| row.get(0),
                )?;
                Ok(count > 0)
            })
            .map_err(core_err)
    }

    fn all_subtasks_done(&self, task_id: &str) -> Result<bool, RpcError> {
        self.db
            .with(|conn| {
                let total: i64 = conn.query_row(
                    "SELECT count(*) FROM subtasks WHERE task_id = ?1",
                    params![task_id],
                    |row| row.get(0),
                )?;
                let remaining: i64 = conn.query_row(
                    "SELECT count(*) FROM subtasks WHERE task_id = ?1 AND status != 'done'",
                    params![task_id],
                    |row| row.get(0),
                )?;
                Ok(total > 0 && remaining == 0)
            })
            .map_err(core_err)
    }

    pub fn tasks_create(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskCreateParams = parse(params)?;
        let title = params.title.trim().to_string();
        let goal = params.goal.trim().to_string();
        let complexity = params
            .complexity
            .as_deref()
            .map(str::trim)
            .map(str::to_string);
        if title.is_empty() {
            return Err(invalid("title is empty"));
        }
        if goal.is_empty() {
            return Err(invalid("goal is empty"));
        }
        if params.spec.trim().is_empty() {
            return Err(invalid("spec is empty"));
        }
        if let Some(complexity) = &complexity
            && complexity_rules(complexity).is_none()
        {
            return Err(invalid(
                "complexity must be trivial, simple, moderate or complex",
            ));
        }
        let cwd_path = std::path::PathBuf::from(params.cwd.trim());
        if !cwd_path.is_absolute() || !cwd_path.is_dir() {
            return Err(invalid("cwd must be an existing absolute directory"));
        }
        let cwd_path = cwd_path
            .canonicalize()
            .map_err(|error| invalid(format!("cannot resolve cwd: {error}")))?;
        let cwd = cwd_path.display().to_string();
        if params.subtasks.is_empty() {
            return Err(invalid("at least one subtask is required"));
        }
        let max_bots_setting =
            self.setting_usize("limits.max_bots_per_task", DEFAULT_MAX_BOTS, 1, 16);
        let max_subtasks_setting =
            self.setting_usize("limits.max_subtasks_per_task", DEFAULT_MAX_SUBTASKS, 1, 50);
        // 先校验计划，再登记项目和创建 worktree，避免坏请求留下多余的仓库状态。
        self.db
            .with(|conn| {
                validate_plan(
                    conn,
                    complexity.as_deref(),
                    &params.subtasks,
                    &[],
                    max_bots_setting,
                    max_subtasks_setting,
                )
            })
            .map_err(core_err)?;
        let project = self.resolve_project(&cwd_path, params.project_id.as_deref())?;

        let task_id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        let plan_approval = self.approval_policy() == "plan";
        let ids: Vec<String> = (0..params.subtasks.len())
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        let spec = params.spec.clone();
        let subtasks_spec = params.subtasks.clone();
        let git_setup = if project.kind == "git" {
            Some(self.prepare_git_task(&project, &task_id, &title)?)
        } else {
            None
        };
        if let Some(setup) = &git_setup
            && let Err(error) = self.sync_spec_to_worktree(&setup.worktree, &spec)
        {
            self.cleanup_git_setup(&project, setup);
            return Err(core_err(error));
        }
        let project_id = project.id.clone();
        let git_branch = git_setup.as_ref().map(|setup| setup.branch.clone());
        let git_worktree = git_setup
            .as_ref()
            .map(|setup| setup.worktree.display().to_string());
        let git_base_ref = git_setup.as_ref().and_then(|setup| setup.base_ref.clone());
        let git_base_commit = git_setup.as_ref().map(|setup| setup.base_commit.clone());
        let git_base_branch = git_setup
            .as_ref()
            .and_then(|setup| setup.base_branch.clone());
        let result = self
            .events
            .transact(|tx| {
                let kinds = validate_plan(
                    tx.conn(),
                    complexity.as_deref(),
                    &subtasks_spec,
                    &[],
                    max_bots_setting,
                    max_subtasks_setting,
                )?;
                // spec 落盘，供用户和之后的任务查看；校验通过后再写，避免留下失败请求的目录。
                self.write_spec(&task_id, &spec)?;
                tx.conn().execute(
                    "INSERT INTO tasks (id, title, goal, spec, complexity, status, cwd,
                         project_id, branch, worktree_path, base_ref, base_commit, base_branch,
                         created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?14, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
                    params![
                        task_id,
                        title,
                        goal,
                        spec,
                        complexity,
                        cwd,
                        project_id,
                        git_branch,
                        git_worktree,
                        git_base_ref,
                        git_base_commit,
                        git_base_branch,
                        now,
                        if plan_approval { "draft" } else { "active" }
                    ],
                )?;
                for (idx, item) in subtasks_spec.iter().enumerate() {
                    let depends: Vec<String> = item
                        .depends_on
                        .iter()
                        .map(|i| ids[*i].clone())
                        .collect();
                    tx.conn().execute(
                        "INSERT INTO subtasks (id, task_id, idx, title, description, acceptance, bot_id, kind, depends_on, status, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?10)",
                        params![
                            ids[idx],
                            task_id,
                            idx as i64,
                            item.title.trim(),
                            item.description.trim(),
                            item.acceptance.trim(),
                            item.bot_id,
                            kinds[idx],
                            serde_json::to_string(&depends)?,
                            now
                        ],
                    )?;
                }
                let task = fetch_task(tx.conn(), &task_id)?.expect("just inserted");
                let subtasks = list_subtasks(tx.conn(), &task_id)?;
                let approval = if plan_approval {
                    let payload = json!({
                        "task_id": task.id,
                        "title": task.title,
                        "goal": task.goal,
                        "spec": spec,
                        "complexity": complexity,
                        "subtasks": subtasks.iter().map(|subtask| json!({
                            "idx": subtask.idx,
                            "title": subtask.title,
                            "description": subtask.description,
                            "acceptance": subtask.acceptance,
                            "kind": subtask.kind,
                            "bot_id": subtask.bot_id,
                        })).collect::<Vec<_>>(),
                    });
                    let detail: String = spec.chars().take(4000).collect();
                    let approval = sujinn_core::approvals::insert_in(
                        tx.conn(),
                        "task_plan",
                        &format!("批准任务计划：{}", task.title),
                        Some(&detail),
                        Some(&task.id),
                        None,
                        &payload,
                    )?;
                    tx.append(KIND_APPROVAL_CREATED, json!({ "approval": approval }))?;
                    Some(approval)
                } else {
                    None
                };
                tx.append(KIND_TASK_CREATED, json!({ "task": task }))?;
                for subtask in &subtasks {
                    tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": subtask }))?;
                }
                Ok(TaskCreateResult { task, subtasks, approval })
            });
        let result = match result {
            Ok(result) => result,
            Err(error) => {
                if let Some(setup) = &git_setup {
                    self.cleanup_git_setup(&project, setup);
                }
                return Err(core_err(error));
            }
        };
        if let Some(approval) = &result.approval {
            self.approvals.announce(approval);
        }
        to_value(result)
    }

    pub fn tasks_get(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskGetParams = parse(params)?;
        let mut detail = self
            .db
            .with(|conn| {
                let task = fetch_task(conn, &params.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", params.task_id)))?;
                let subtasks = list_subtasks(conn, &params.task_id)?;
                Ok(TaskDetail { task, subtasks })
            })
            .map_err(core_err)?;
        detail.task.spec = Some(self.latest_spec(&detail.task));
        to_value(detail)
    }

    pub fn tasks_list(&self) -> Result<Value, RpcError> {
        let mut tasks = self
            .db
            .with(|conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT {TASK_COLUMNS} FROM tasks ORDER BY created_at DESC LIMIT 100"
                ))?;
                let rows = stmt.query_map([], task_from_row)?;
                let mut out = Vec::new();
                for row in rows {
                    out.push(row?);
                }
                Ok(out)
            })
            .map_err(core_err)?;
        for task in &mut tasks {
            task.spec = Some(self.latest_spec(task));
        }
        to_value(TaskListResult { tasks })
    }

    /// 重规划：只改传入的部分。给了子任务就替换所有未完成的子任务，已完成的保留。
    pub fn tasks_update_plan(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskUpdatePlanParams = parse(params)?;
        if params.spec.is_none() && params.complexity.is_none() && params.subtasks.is_none() {
            return Err(invalid(
                "nothing to update: give spec, complexity or subtasks",
            ));
        }
        if params.complexity.is_some() && params.subtasks.is_none() {
            return Err(invalid(
                "complexity can only change together with a new subtask list",
            ));
        }
        if params
            .subtasks
            .as_ref()
            .is_some_and(|subtasks| subtasks.is_empty())
        {
            return Err(invalid(
                "subtasks must not be empty; use task_cancel to stop the task",
            ));
        }
        if params.spec.is_some()
            && params
                .spec
                .as_deref()
                .map(|spec| spec.trim().is_empty())
                .unwrap_or(false)
        {
            return Err(invalid("spec is empty"));
        }
        if self.has_runs(&params.task_id) {
            return Err(invalid("workers are still stopping; try again in a moment"));
        }
        let (max_bots_setting, max_subtasks_setting) = self.plan_settings();
        let now = now_ms();
        let mut created_approval: Option<Approval> = None;
        let result = self
            .events
            .transact(|tx| {
                let task = fetch_task(tx.conn(), &params.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", params.task_id)))?;
                if task.status == "cancelled" {
                    return Err(CoreError::Invalid(
                        "cancelled tasks cannot be replanned".to_string(),
                    ));
                }
                if params.subtasks.is_some()
                    && task.branch.is_some()
                    && task.worktree_path.is_none()
                {
                    return Err(CoreError::Invalid(
                        "the task's worktree was removed; create a new task instead of replanning"
                            .to_string(),
                    ));
                }
                if params.subtasks.is_some() {
                    let running: i64 = tx.conn().query_row(
                        "SELECT count(*) FROM subtasks WHERE task_id = ?1 AND status = 'running'",
                        params![task.id],
                        |row| row.get(0),
                    )?;
                    if running > 0 {
                        return Err(CoreError::Invalid(
                            "some subtasks are still running; pause the task and wait for them to stop"
                                .to_string(),
                        ));
                    }
                }
                let kept: Vec<Subtask> = list_subtasks(tx.conn(), &task.id)?
                    .into_iter()
                    .filter(|subtask| subtask.status == "done")
                    .collect();
                let kept_bots: Vec<String> =
                    kept.iter().map(|subtask| subtask.bot_id.clone()).collect();
                let complexity = params
                    .complexity
                    .clone()
                    .or_else(|| task.complexity.clone());
                let mut kinds = Vec::new();
                if let Some(specs) = &params.subtasks {
                    kinds = validate_plan(
                        tx.conn(),
                        complexity.as_deref(),
                        specs,
                        &kept_bots,
                        max_bots_setting,
                        max_subtasks_setting,
                    )?;
                }
                if params.spec.is_some() || params.subtasks.is_some() {
                    let new_spec = params
                        .spec
                        .as_deref()
                        .map(str::trim)
                        .map(str::to_string)
                        .unwrap_or_else(|| task.spec.clone().unwrap_or_default());
                    let new_complexity = if params.subtasks.is_some() {
                        complexity.clone()
                    } else {
                        task.complexity.clone()
                    };
                    let new_status = if params.subtasks.is_some() {
                        if task.status == "draft" { "draft" } else { "active" }
                    } else {
                        task.status.as_str()
                    };
                    tx.conn().execute(
                        "UPDATE tasks SET spec = ?1, complexity = ?2, status = ?3, updated_at = ?4 WHERE id = ?5",
                        params![new_spec, new_complexity, new_status, now, task.id],
                    )?;
                    if let Some(spec) = &params.spec {
                        self.write_spec(&task.id, spec.trim())?;
                        if let Some(worktree) = &task.worktree_path
                            && let Err(error) =
                                self.sync_spec_to_worktree(std::path::Path::new(worktree), spec.trim())
                        {
                            tracing::warn!(
                                "cannot update the spec in worktree {}: {error}",
                                worktree
                            );
                        }
                    }
                    if params.subtasks.is_some() {
                        tx.conn().execute(
                            "UPDATE tasks SET merge_error = NULL WHERE id = ?1",
                            params![task.id],
                        )?;
                    }
                }
                if let Some(specs) = &params.subtasks {
                    tx.conn().execute(
                        "DELETE FROM subtasks WHERE task_id = ?1 AND status != 'done'",
                        params![task.id],
                    )?;
                    let base_idx = kept
                        .iter()
                        .map(|subtask| subtask.idx)
                        .max()
                        .map(|idx| idx + 1)
                        .unwrap_or(0);
                    let ids: Vec<String> = (0..specs.len())
                        .map(|_| uuid::Uuid::new_v4().to_string())
                        .collect();
                    for (offset, item) in specs.iter().enumerate() {
                        let depends: Vec<String> = item
                            .depends_on
                            .iter()
                            .map(|index| ids[*index].clone())
                            .collect();
                        tx.conn().execute(
                            "INSERT INTO subtasks (id, task_id, idx, title, description, acceptance, bot_id, kind, depends_on, status, created_at, updated_at)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 'pending', ?10, ?10)",
                            params![
                                ids[offset],
                                task.id,
                                base_idx + offset as i64,
                                item.title.trim(),
                                item.description.trim(),
                                item.acceptance.trim(),
                                item.bot_id,
                                kinds[offset],
                                serde_json::to_string(&depends)?,
                                now
                            ],
                        )?;
                    }
                }
                let detail = fetch_detail(tx.conn(), &task.id)?.expect("the task still exists");
                if task.status == "draft" && params.subtasks.is_some() {
                    for approval in sujinn_core::approvals::cancel_pending_for_task_in(
                        tx.conn(), &task.id,
                    )? {
                        tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                    }
                    let payload = json!({
                        "task_id": detail.task.id,
                        "title": detail.task.title,
                        "goal": detail.task.goal,
                        "spec": detail.task.spec,
                        "complexity": detail.task.complexity,
                        "subtasks": detail.subtasks.iter().map(|subtask| json!({
                            "idx": subtask.idx,
                            "title": subtask.title,
                            "description": subtask.description,
                            "acceptance": subtask.acceptance,
                            "kind": subtask.kind,
                            "bot_id": subtask.bot_id,
                        })).collect::<Vec<_>>(),
                    });
                    let spec = detail.task.spec.clone().unwrap_or_default();
                    let approval = sujinn_core::approvals::insert_in(
                        tx.conn(),
                        "task_plan",
                        &format!("批准任务计划：{}", detail.task.title),
                        Some(&spec.chars().take(4000).collect::<String>()),
                        Some(&detail.task.id),
                        None,
                        &payload,
                    )?;
                    tx.append(KIND_APPROVAL_CREATED, json!({ "approval": approval }))?;
                    created_approval = Some(approval);
                }
                tx.append(KIND_TASK_UPDATED, json!({ "task": detail.task.clone() }))?;
                for subtask in detail
                    .subtasks
                    .iter()
                    .filter(|subtask| subtask.status == "pending")
                {
                    tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": subtask }))?;
                }
                Ok(detail)
            })
            .map_err(core_err)?;
        let mut detail = result;
        detail.task.spec = Some(self.latest_spec(&detail.task));
        to_value(detail)
    }

    pub fn tasks_pause(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskIdParams = parse(params)?;
        let now = now_ms();
        let (mut detail, changed) = self
            .events
            .transact(|tx| {
                let task = fetch_task(tx.conn(), &params.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", params.task_id)))?;
                match task.status.as_str() {
                    "paused" => Ok((
                        fetch_detail(tx.conn(), &task.id)?.expect("the task still exists"),
                        false,
                    )),
                    "active" => {
                        tx.conn().execute(
                            "UPDATE tasks SET status = 'paused', updated_at = ?1 WHERE id = ?2",
                            params![now, task.id],
                        )?;
                        let running: Vec<Subtask> = list_subtasks(tx.conn(), &task.id)?
                            .into_iter()
                            .filter(|subtask| subtask.status == "running")
                            .collect();
                        for subtask in running {
                            tx.conn().execute(
                                "UPDATE subtasks SET status = 'interrupted', last_error = ?1, updated_at = ?2 WHERE id = ?3 AND status = 'running'",
                                params![PAUSE_ERROR, now, subtask.id],
                            )?;
                            let updated = fetch_subtask(tx.conn(), &subtask.id)?
                                .expect("the subtask still exists");
                            tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                        }
                        for approval in sujinn_core::approvals::cancel_pending_permissions_for_task_in(
                            tx.conn(), &task.id,
                        )? {
                            tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                        }
                        let detail = fetch_detail(tx.conn(), &task.id)?
                            .expect("the task still exists");
                        tx.append(KIND_TASK_UPDATED, json!({ "task": detail.task.clone() }))?;
                        Ok((detail, true))
                    }
                    other => Err(CoreError::Invalid(format!(
                        "only active tasks can be paused (the task is {other})"
                    ))),
                }
            })
            .map_err(core_err)?;
        if changed {
            self.cancel_runs(&params.task_id);
        }
        detail.task.spec = Some(self.latest_spec(&detail.task));
        to_value(detail)
    }

    pub fn tasks_resume(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskIdParams = parse(params)?;
        if self.has_runs(&params.task_id) {
            return Err(invalid("workers are still stopping; try again in a moment"));
        }
        let now = now_ms();
        let mut detail = self
            .events
            .transact(|tx| {
                let task = fetch_task(tx.conn(), &params.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", params.task_id)))?;
                match task.status.as_str() {
                    "active" | "paused" => {
                        let interrupted: Vec<Subtask> = list_subtasks(tx.conn(), &task.id)?
                            .into_iter()
                            .filter(|subtask| subtask.status == "interrupted")
                            .collect();
                        let activating = task.status == "paused";
                        if activating {
                            tx.conn().execute(
                                "UPDATE tasks SET status = 'active', updated_at = ?1 WHERE id = ?2 AND status = 'paused'",
                                params![now, task.id],
                            )?;
                        }
                        for subtask in &interrupted {
                            tx.conn().execute(
                                "UPDATE subtasks SET status = 'ready', note = ?1, last_error = NULL, updated_at = ?2 WHERE id = ?3 AND status = 'interrupted'",
                                params![RESUME_NOTE, now, subtask.id],
                            )?;
                            let updated = fetch_subtask(tx.conn(), &subtask.id)?
                                .expect("the subtask still exists");
                            tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                        }
                        let detail = fetch_detail(tx.conn(), &task.id)?
                            .expect("the task still exists");
                        if activating || !interrupted.is_empty() {
                            tx.append(KIND_TASK_UPDATED, json!({ "task": detail.task.clone() }))?;
                        }
                        Ok(detail)
                    }
                    other => Err(CoreError::Invalid(format!(
                        "only paused or active tasks can be resumed (the task is {other})"
                    ))),
                }
            })
            .map_err(core_err)?;
        detail.task.spec = Some(self.latest_spec(&detail.task));
        to_value(detail)
    }

    pub fn tasks_cancel(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskIdParams = parse(params)?;
        let now = now_ms();
        let (mut detail, changed) = self
            .events
            .transact(|tx| {
                let task = fetch_task(tx.conn(), &params.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", params.task_id)))?;
                match task.status.as_str() {
                    "cancelled" => Ok((
                        fetch_detail(tx.conn(), &task.id)?.expect("the task still exists"),
                        false,
                    )),
                    "active" | "paused" | "failed" | "draft" => {
                        tx.conn().execute(
                            "UPDATE tasks SET status = 'cancelled', updated_at = ?1 WHERE id = ?2",
                            params![now, task.id],
                        )?;
                        let unfinished: Vec<Subtask> = list_subtasks(tx.conn(), &task.id)?
                            .into_iter()
                            .filter(|subtask| {
                                matches!(
                                    subtask.status.as_str(),
                                    "pending"
                                        | "ready"
                                        | "awaiting_approval"
                                        | "running"
                                        | "awaiting_review"
                                        | "interrupted"
                                )
                            })
                            .collect();
                        for subtask in unfinished {
                            let error = (subtask.status == "running").then_some(CANCEL_ERROR);
                            tx.conn().execute(
                                "UPDATE subtasks SET status = 'cancelled', last_error = COALESCE(?1, last_error), updated_at = ?2 WHERE id = ?3",
                                params![error, now, subtask.id],
                            )?;
                            let updated = fetch_subtask(tx.conn(), &subtask.id)?
                                .expect("the subtask still exists");
                            tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                        }
                        for approval in sujinn_core::approvals::cancel_pending_for_task_in(
                            tx.conn(), &task.id,
                        )? {
                            tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                        }
                        let detail = fetch_detail(tx.conn(), &task.id)?
                            .expect("the task still exists");
                        tx.append(KIND_TASK_UPDATED, json!({ "task": detail.task.clone() }))?;
                        Ok((detail, true))
                    }
                    other => Err(CoreError::Invalid(format!(
                        "only active, paused, failed or draft tasks can be cancelled (the task is {other})"
                    ))),
                }
            })
            .map_err(core_err)?;
        if changed {
            self.cancel_runs(&params.task_id);
        }
        detail.task.spec = Some(self.latest_spec(&detail.task));
        to_value(detail)
    }

    /// 记录用户的审批决定，并应用计划/子任务审批的状态变化。
    pub fn approvals_resolve(&self, params: Value, actor: &str) -> Result<Value, RpcError> {
        let params: ApprovalResolveParams = parse(params)?;
        let existing = sujinn_core::approvals::fetch(&self.db, &params.approval_id)
            .map_err(core_err)?
            .ok_or_else(|| not_found(format!("no approval {}", params.approval_id)))?;
        if existing.status != "pending" {
            return Err(invalid(format!(
                "approval {} is already {}",
                existing.id, existing.status
            )));
        }
        if existing.kind == "merge" {
            return self.resolve_merge_approval(
                &existing,
                params.approved,
                actor,
                params.reason.as_deref(),
            );
        }
        if existing.kind == "permission" {
            let approval = self
                .approvals
                .resolve(
                    &existing.id,
                    params.approved,
                    actor,
                    params.reason.as_deref(),
                )
                .map_err(memory_error)?;
            return to_value(ApprovalResolveResult {
                approval,
                task: None,
                subtask: None,
            });
        }
        let approved = params.approved;
        let reason = params.reason.clone();
        let approval_id = existing.id.clone();
        let (approval, task, subtask) = self
            .events
            .transact(|tx| {
                let approval = sujinn_core::approvals::resolve_in(
                    tx.conn(),
                    &approval_id,
                    approved,
                    actor,
                    reason.as_deref(),
                )?;
                tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                let mut task: Option<Task> = None;
                let mut subtask: Option<Subtask> = None;
                match approval.kind.as_str() {
                    "task_plan" => {
                        let Some(task_id) = approval.task_id.as_deref() else {
                            return Ok((approval, None, None));
                        };
                        let now = now_ms();
                        if approved {
                            let changed = tx.conn().execute(
                                "UPDATE tasks SET status = 'active', updated_at = ?1
                                 WHERE id = ?2 AND status = 'draft'",
                                params![now, task_id],
                            )? > 0;
                            if changed {
                                let current = fetch_task(tx.conn(), task_id)?.ok_or_else(|| {
                                    CoreError::NotFound("task vanished".to_string())
                                })?;
                                tx.append(KIND_TASK_UPDATED, json!({ "task": current }))?;
                                task = Some(current);
                            }
                        } else {
                            let changed = tx.conn().execute(
                                "UPDATE tasks SET status = 'cancelled', updated_at = ?1
                                 WHERE id = ?2 AND status = 'draft'",
                                params![now, task_id],
                            )? > 0;
                            if changed {
                                let unfinished = list_subtasks(tx.conn(), task_id)?;
                                for item in unfinished.into_iter().filter(|item| {
                                    matches!(
                                        item.status.as_str(),
                                        "pending" | "ready" | "awaiting_approval"
                                    )
                                }) {
                                    tx.conn().execute(
                                        "UPDATE subtasks SET status = 'cancelled', last_error = ?1,
                                             updated_at = ?2 WHERE id = ?3",
                                        params!["用户拒绝了任务计划", now, item.id],
                                    )?;
                                    if let Some(updated) = fetch_subtask(tx.conn(), &item.id)? {
                                        tx.append(
                                            KIND_SUBTASK_UPDATED,
                                            json!({ "subtask": updated }),
                                        )?;
                                    }
                                }
                                let current = fetch_task(tx.conn(), task_id)?.ok_or_else(|| {
                                    CoreError::NotFound("task vanished".to_string())
                                })?;
                                tx.append(KIND_TASK_UPDATED, json!({ "task": current }))?;
                                task = Some(current);
                            }
                        }
                    }
                    "subtask_step" => {
                        let Some(subtask_id) = approval.subtask_id.as_deref() else {
                            return Ok((approval, None, None));
                        };
                        let now = now_ms();
                        let changed = if approved {
                            tx.conn().execute(
                                "UPDATE subtasks SET status = 'ready', step_approved = 1,
                                     updated_at = ?1
                                 WHERE id = ?2 AND status = 'awaiting_approval'",
                                params![now, subtask_id],
                            )? > 0
                        } else {
                            tx.conn().execute(
                                "UPDATE subtasks SET status = 'failed', step_approved = 0,
                                     last_error = ?1, updated_at = ?2
                                 WHERE id = ?3 AND status = 'awaiting_approval'",
                                params!["用户拒绝了子任务", now, subtask_id],
                            )? > 0
                        };
                        if changed && let Some(current) = fetch_subtask(tx.conn(), subtask_id)? {
                            tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": current }))?;
                            subtask = Some(current);
                        }
                    }
                    _ => {}
                }
                Ok((approval, task, subtask))
            })
            .map_err(core_err)?;
        if let Err(error) =
            sujinn_core::audit(&self.db, actor, "approvals.resolve", Some(&approval.id))
        {
            tracing::warn!("audit write failed: {error}");
        }
        if !actor.starts_with("agent:") {
            self.notify_lead(format!(
                "[系统事件] 审批 {}（{}）已由 {actor} {}。{}\n任务/子任务状态：{} / {}",
                approval.id,
                approval.title,
                if approved { "批准" } else { "拒绝" },
                approval.reason.as_deref().unwrap_or(""),
                task.as_ref()
                    .map(|task| task.status.as_str())
                    .unwrap_or("-"),
                subtask
                    .as_ref()
                    .map(|subtask| subtask.status.as_str())
                    .unwrap_or("-"),
            ));
        }
        to_value(ApprovalResolveResult {
            approval,
            task,
            subtask,
        })
    }

    fn resolve_merge_approval(
        &self,
        approval: &Approval,
        approved: bool,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<Value, RpcError> {
        if !approved {
            let resolved = self
                .events
                .transact(|tx| {
                    let approval = sujinn_core::approvals::resolve_in(
                        tx.conn(),
                        &approval.id,
                        false,
                        actor,
                        reason,
                    )?;
                    tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                    Ok(approval)
                })
                .map_err(core_err)?;
            if let Err(error) =
                sujinn_core::audit(&self.db, actor, "approvals.resolve", Some(&approval.id))
            {
                tracing::warn!("audit write failed: {error}");
            }
            let task = approval
                .task_id
                .as_deref()
                .map(|task_id| self.db.with(|conn| fetch_task(conn, task_id)))
                .transpose()
                .map_err(core_err)?
                .flatten();
            if !actor.starts_with("agent:") {
                self.notify_lead(format!(
                    "[系统事件] 合并审批 {} 已被 {actor} 拒绝，任务保持不动。",
                    approval.id
                ));
            }
            return to_value(ApprovalResolveResult {
                approval: resolved,
                task,
                subtask: None,
            });
        }
        // 先记录批准，再执行合并；合并失败会把错误返回给调用方。
        let resolved = self
            .events
            .transact(|tx| {
                let approval = sujinn_core::approvals::resolve_in(
                    tx.conn(),
                    &approval.id,
                    true,
                    actor,
                    reason,
                )?;
                tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                Ok(approval)
            })
            .map_err(core_err)?;
        if let Err(error) =
            sujinn_core::audit(&self.db, actor, "approvals.resolve", Some(&approval.id))
        {
            tracing::warn!("audit write failed: {error}");
        }
        let task_id = approval
            .task_id
            .clone()
            .ok_or_else(|| invalid("merge approval has no task id"))?;
        let action = approval
            .payload
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("merge")
            .to_string();
        let execution = self.perform_merge(&TaskMergeParams {
            task_id: task_id.clone(),
            action,
        })?;
        let task = execution.detail.task;
        let message = execution.message;
        if !actor.starts_with("agent:") {
            self.notify_lead(format!(
                "[系统事件] 合并审批 {} 已批准，合并结果：{}",
                resolved.id,
                message.unwrap_or_else(|| "已完成".to_string())
            ));
        }
        to_value(ApprovalResolveResult {
            approval: resolved,
            task: Some(task),
            subtask: None,
        })
    }

    pub fn tasks_diff(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskIdParams = parse(params)?;
        let task = self
            .db
            .with(|conn| fetch_task(conn, &params.task_id))
            .map_err(core_err)?
            .ok_or_else(|| not_found(format!("no task {}", params.task_id)))?;
        let (_, repo) = self.task_git_context(&task)?;
        if self.task_has_running_work(&task.id)? {
            return Err(invalid(
                "workers are still running; wait for them to finish",
            ));
        }
        let Some(branch) = task.branch.clone() else {
            return Err(invalid("the task has no git branch"));
        };
        let Some(base_commit) = task.base_commit.clone() else {
            return Err(invalid("the task has no base commit"));
        };
        if task.worktree_path.is_some() {
            self.ensure_task_committed(&task)?;
        }
        if !workspace::branch_exists(&repo, &branch).map_err(core_err)? {
            return Err(invalid(format!("branch `{branch}` no longer exists")));
        }
        let diff = workspace::branch_diff(&repo, &branch, &base_commit).map_err(core_err)?;
        to_value(TaskDiffResult {
            task_id: task.id,
            branch: Some(branch),
            base_ref: task.base_ref,
            base_commit: Some(base_commit),
            head: Some(diff.head),
            worktree_path: task.worktree_path,
            diff_stat: diff.diff_stat,
            files: diff.files,
            commits: diff.commits,
        })
    }

    pub fn tasks_merge(&self, params: Value) -> Result<Value, RpcError> {
        let params: TaskMergeParams = parse(params)?;
        let action = params.action.trim().to_string();
        if !matches!(action.as_str(), "merge" | "keep" | "discard") {
            return Err(invalid("action must be merge, keep or discard"));
        }
        let dangerous = settings::effective(&self.db, "approval.dangerous_actions")
            .ok()
            .flatten()
            .unwrap_or_else(|| "merge".to_string());
        let dangerous = dangerous
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .collect::<Vec<_>>();
        let gated = (action == "merge" && dangerous.contains(&"merge"))
            || (action == "discard" && dangerous.contains(&"delete"));
        if gated {
            let task = self
                .db
                .with(|conn| fetch_task(conn, &params.task_id))
                .map_err(core_err)?
                .ok_or_else(|| not_found(format!("no task {}", params.task_id)))?;
            if task.branch.is_none() {
                return Err(invalid("the task has no git branch"));
            }
            if task.worktree_path.is_none() {
                return Err(invalid("the task has no worktree to merge or clean up"));
            }
            if self.task_has_running_work(&task.id)? {
                return Err(invalid(
                    "workers are still running; wait for them to finish",
                ));
            }
            if action == "merge" && task.status == "cancelled" {
                return Err(invalid("the task is cancelled"));
            }
            if action != "discard" && !self.all_subtasks_done(&task.id)? {
                return Err(invalid(
                    "all subtasks must be accepted before merging or keeping the branch",
                ));
            }
            if action == "merge" && task.base_branch.is_none() {
                return Err(invalid(
                    "the task was not created from a local base branch; merge manually or choose keep",
                ));
            }
            let pending = self
                .approvals
                .list(Some("pending"), Some(&task.id), 20)
                .map_err(core_err)?;
            let approval = match pending.into_iter().find(|approval| {
                approval.kind == "merge"
                    && approval.payload["action"].as_str() == Some(action.as_str())
            }) {
                Some(approval) => approval,
                None => {
                    let detail = if action == "merge" {
                        format!(
                            "把任务分支 `{}` 合并到 `{}`（需要主检出干净且在该分支上）。",
                            task.branch.as_deref().unwrap_or("-"),
                            task.base_branch.as_deref().unwrap_or("-")
                        )
                    } else {
                        format!(
                            "丢弃任务分支 `{}`：删除 worktree 和分支，任务取消。",
                            task.branch.as_deref().unwrap_or("-")
                        )
                    };
                    let title = if action == "merge" {
                        format!("批准合并：{}", task.title)
                    } else {
                        format!("批准丢弃任务分支：{}", task.title)
                    };
                    self.approvals
                        .create(
                            "merge",
                            &title,
                            Some(&detail),
                            Some(&task.id),
                            None,
                            &json!({ "task_id": task.id, "action": action }),
                        )
                        .map_err(core_err)?
                }
            };
            let detail = self
                .db
                .with(|conn| fetch_detail(conn, &task.id))
                .map_err(core_err)?
                .ok_or_else(|| not_found(format!("no task {}", task.id)))?;
            let TaskDetail { mut task, subtasks } = detail;
            task.spec = Some(self.latest_spec(&task));
            let branch = task.branch.clone();
            return to_value(TaskMergeResult {
                task,
                subtasks,
                action,
                branch,
                merged: false,
                message: Some("等待用户审批；批准后会用同一种操作完成合并/丢弃".to_string()),
                approval: Some(approval),
            });
        }
        let execution = self.perform_merge(&params)?;
        let TaskDetail { mut task, subtasks } = execution.detail;
        task.spec = Some(self.latest_spec(&task));
        to_value(TaskMergeResult {
            task,
            subtasks,
            action,
            branch: execution.branch,
            merged: execution.merged,
            message: execution.message,
            approval: None,
        })
    }

    /// 真正执行 merge / keep / discard（不带审批闸门）。
    fn perform_merge(&self, params: &TaskMergeParams) -> Result<MergeExecution, RpcError> {
        let action = params.action.trim().to_string();
        if !matches!(action.as_str(), "merge" | "keep" | "discard") {
            return Err(invalid("action must be merge, keep or discard"));
        }
        let task = self
            .db
            .with(|conn| fetch_task(conn, &params.task_id))
            .map_err(core_err)?
            .ok_or_else(|| not_found(format!("no task {}", params.task_id)))?;
        let (_, repo) = self.task_git_context(&task)?;
        let Some(branch) = task.branch.clone() else {
            return Err(invalid("the task has no git branch"));
        };
        if self.task_has_running_work(&task.id)? {
            return Err(invalid(
                "workers are still running; wait for them to finish",
            ));
        }
        let Some(worktree) = task.worktree_path.clone() else {
            return Err(invalid("the task has no worktree to merge or clean up"));
        };
        let worktree_path = std::path::PathBuf::from(&worktree);
        let all_done = self.all_subtasks_done(&task.id)?;
        let now = now_ms();

        let (detail, merged, message) = if action == "discard" {
            workspace::remove_worktree(&repo, &worktree_path, true).map_err(core_err)?;
            workspace::delete_branch(&repo, &branch, true).map_err(core_err)?;
            let detail = self
                .events
                .transact(|tx| {
                    tx.conn().execute(
                        "UPDATE tasks SET status = 'cancelled', merged_at = NULL, merge_error = NULL,
                             worktree_path = NULL, branch_deleted_at = ?1, updated_at = ?1
                         WHERE id = ?2",
                        params![now, task.id],
                    )?;
                    let unfinished: Vec<Subtask> = list_subtasks(tx.conn(), &task.id)?
                        .into_iter()
                        .filter(|subtask| {
                            matches!(
                                subtask.status.as_str(),
                                "pending"
                                    | "ready"
                                    | "running"
                                    | "awaiting_review"
                                    | "interrupted"
                            )
                        })
                        .collect();
                    for subtask in unfinished {
                        tx.conn().execute(
                            "UPDATE subtasks SET status = 'cancelled', last_error = COALESCE(last_error, ?1), updated_at = ?2 WHERE id = ?3",
                            params![CANCEL_ERROR, now, subtask.id],
                        )?;
                        let updated = fetch_subtask(tx.conn(), &subtask.id)?
                            .expect("the subtask still exists");
                        tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                    }
                    for approval in sujinn_core::approvals::cancel_pending_for_task_in(
                        tx.conn(), &task.id,
                    )? {
                        tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
                    }
                    let task = fetch_task(tx.conn(), &task.id)?.expect("task exists");
                    tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                    fetch_detail(tx.conn(), &task.id)?
                        .ok_or_else(|| CoreError::NotFound("task vanished".to_string()))
                })
                .map_err(core_err)?;
            (
                detail,
                false,
                format!("worktree and branch `{branch}` removed"),
            )
        } else {
            if task.status == "cancelled" {
                return Err(invalid("the task is cancelled"));
            }
            if !all_done {
                return Err(invalid(
                    "all subtasks must be accepted before merging or keeping the branch",
                ));
            }
            self.ensure_task_committed(&task)?;
            if action == "merge" {
                let Some(base_branch) = task.base_branch.clone() else {
                    return Err(invalid(
                        "the task was not created from a local base branch; merge manually or choose keep",
                    ));
                };
                let merge_message = format!("Merge task {} ({})", task.title, task.id);
                let outcome = workspace::merge_branch(&repo, &branch, &base_branch, &merge_message)
                    .map_err(core_err)?;
                let (conflict, already) = match outcome {
                    workspace::MergeOutcome::Conflict { message } => (Some(message), false),
                    workspace::MergeOutcome::AlreadyMerged => (None, true),
                    workspace::MergeOutcome::Merged => (None, false),
                };
                if let Some(message) = conflict {
                    self.events
                        .transact(|tx| {
                            tx.conn().execute(
                                "UPDATE tasks SET status = 'paused', merge_error = ?1, updated_at = ?2 WHERE id = ?3",
                                params![message, now, task.id],
                            )?;
                            let task = fetch_task(tx.conn(), &task.id)?.expect("task exists");
                            tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                            Ok(())
                        })
                        .map_err(core_err)?;
                    return Err(RpcError::new(
                        "merge_conflict",
                        format!("{message}; the task was paused"),
                    ));
                }
                workspace::remove_worktree(&repo, &worktree_path, true).map_err(core_err)?;
                let detail = self
                    .events
                    .transact(|tx| {
                        tx.conn().execute(
                            "UPDATE tasks SET status = 'done', merged_at = ?1, merge_error = NULL,
                                 worktree_path = NULL, updated_at = ?1
                             WHERE id = ?2",
                            params![now, task.id],
                        )?;
                        let task = fetch_task(tx.conn(), &task.id)?.expect("task exists");
                        tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                        fetch_detail(tx.conn(), &task.id)?
                            .ok_or_else(|| CoreError::NotFound("task vanished".to_string()))
                    })
                    .map_err(core_err)?;
                let message = if already {
                    format!("base branch `{base_branch}` already contains `{branch}`")
                } else {
                    format!("merged `{branch}` into `{base_branch}`")
                };
                (detail, true, message)
            } else {
                workspace::remove_worktree(&repo, &worktree_path, true).map_err(core_err)?;
                let detail = self
                    .events
                    .transact(|tx| {
                        tx.conn().execute(
                            "UPDATE tasks SET status = 'done', merged_at = NULL, merge_error = NULL,
                                 worktree_path = NULL, updated_at = ?1
                             WHERE id = ?2",
                            params![now, task.id],
                        )?;
                        let task = fetch_task(tx.conn(), &task.id)?.expect("task exists");
                        tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                        fetch_detail(tx.conn(), &task.id)?
                            .ok_or_else(|| CoreError::NotFound("task vanished".to_string()))
                    })
                    .map_err(core_err)?;
                (
                    detail,
                    false,
                    format!("worktree removed; branch `{branch}` kept"),
                )
            }
        };

        Ok(MergeExecution {
            detail,
            branch: Some(branch),
            merged,
            message: Some(message),
        })
    }

    /// 删掉合并完成、已经超过 `workspace.cleanup_days` 的任务分支；worktree 早已删除。
    fn cleanup_merged_branches(&self) {
        let days = self.setting_usize("workspace.cleanup_days", DEFAULT_CLEANUP_DAYS, 0, 3650);
        let cutoff = now_ms() - days as i64 * 24 * 60 * 60 * 1000;
        let candidates = match self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, branch FROM tasks
                 WHERE merged_at IS NOT NULL AND merged_at <= ?1
                   AND branch IS NOT NULL AND branch_deleted_at IS NULL
                   AND worktree_path IS NULL
                 LIMIT 100",
            )?;
            let rows = stmt.query_map(params![cutoff], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        }) {
            Ok(candidates) => candidates,
            Err(error) => {
                tracing::warn!("cannot list merged task branches for cleanup: {error}");
                return;
            }
        };
        let now = now_ms();
        for (task_id, branch) in candidates {
            let task = match self.db.with(|conn| fetch_task(conn, &task_id)) {
                Ok(Some(task)) => task,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!("cannot load task {task_id} for branch cleanup: {error}");
                    continue;
                }
            };
            let Some(project_id) = task.project_id.as_deref() else {
                continue;
            };
            let project = match self.db.with(|conn| fetch_project(conn, project_id)) {
                Ok(Some(project)) => project,
                Ok(None) => continue,
                Err(error) => {
                    tracing::warn!("cannot load project {project_id} for branch cleanup: {error}");
                    continue;
                }
            };
            if project.kind != "git" {
                continue;
            }
            let repo = repo_path(&project);
            match workspace::delete_branch(&repo, &branch, true) {
                Ok(()) => {
                    let _ = self.db.with(|conn| {
                        conn.execute(
                            "UPDATE tasks SET branch_deleted_at = ?1, updated_at = ?1 WHERE id = ?2",
                            params![now, task_id],
                        )?;
                        Ok(())
                    });
                    if let Ok(Some(updated)) = self.db.with(|conn| fetch_task(conn, &task_id)) {
                        self.emit_task(&updated);
                    }
                }
                Err(error) => tracing::warn!(
                    "cannot remove merged branch {branch} for task {task_id}: {error}"
                ),
            }
        }
    }

    pub fn subtasks_get(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskGetParams = parse(params)?;
        let subtask = self
            .db
            .with(|conn| {
                fetch_subtask(conn, &params.subtask_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no subtask {}", params.subtask_id)))
            })
            .map_err(core_err)?;
        to_value(SubtaskResult {
            subtask,
            task: None,
        })
    }

    pub fn subtasks_accept(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskAcceptParams = parse(params)?;
        let now = now_ms();
        let (updated, entered_awaiting_merge) = self
            .events
            .transact(|tx| {
                let sub = fetch_subtask(tx.conn(), &params.subtask_id)?.ok_or_else(|| {
                    CoreError::NotFound(format!("no subtask {}", params.subtask_id))
                })?;
                if sub.status == "done" {
                    // 幂等：重复验收同一次结果不算错。
                    return Ok((sub, false));
                }
                if sub.status != "awaiting_review" {
                    return Err(CoreError::Invalid(format!(
                        "subtask is {}; only awaiting_review can be accepted",
                        sub.status
                    )));
                }
                tx.conn().execute(
                    "UPDATE subtasks SET status = 'done', updated_at = ?1 WHERE id = ?2",
                    params![now, sub.id],
                )?;
                let updated = fetch_subtask(tx.conn(), &sub.id)?.expect("just updated");
                tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;

                let remaining: i64 = tx.conn().query_row(
                    "SELECT count(*) FROM subtasks WHERE task_id = ?1 AND status != 'done'",
                    params![sub.task_id],
                    |row| row.get(0),
                )?;
                if remaining == 0 {
                    let current = fetch_task(tx.conn(), &sub.task_id)?.expect("task exists");
                    let target = if current.worktree_path.is_some() {
                        "awaiting_merge"
                    } else {
                        "done"
                    };
                    tx.conn().execute(
                        "UPDATE tasks SET status = ?1, merge_error = NULL, updated_at = ?2 WHERE id = ?3 AND status IN ('active', 'paused')",
                        params![target, now, sub.task_id],
                    )?;
                    let task = fetch_task(tx.conn(), &sub.task_id)?.expect("task exists");
                    let changed = task.status == target;
                    if changed {
                        tx.append(KIND_TASK_UPDATED, json!({ "task": task.clone() }))?;
                        tx.append(KIND_TASK_ALL_DONE, json!({ "task": task }))?;
                    }
                    return Ok((updated, changed && target == "awaiting_merge"));
                }
                Ok((updated, false))
            })
            .map_err(core_err)?;
        let mut task = self
            .db
            .with(|conn| fetch_task(conn, &updated.task_id))
            .map_err(core_err)?;
        if entered_awaiting_merge
            && let Some(current) = task.clone()
            && let Err(error) = self.ensure_task_committed(&current)
        {
            let message = format!("cannot commit the worktree: {}", error.message);
            let _ = self.db.with(|conn| {
                conn.execute(
                    "UPDATE tasks SET merge_error = ?1, updated_at = ?2 WHERE id = ?3",
                    params![message, now_ms(), current.id],
                )?;
                Ok(())
            });
            task = self
                .db
                .with(|conn| fetch_task(conn, &current.id))
                .map_err(core_err)?;
            if let Some(current) = &task {
                self.emit_task(current);
            }
        }
        to_value(SubtaskResult {
            subtask: updated,
            task,
        })
    }

    /// 退回重做（`subtasks.retry`）或补充要求（`subtasks.send`）。
    fn retry_subtask(&self, subtask_id: &str, note: Option<String>) -> Result<Value, RpcError> {
        let now = now_ms();
        let updated = self
            .events
            .transact(|tx| {
                let sub = fetch_subtask(tx.conn(), subtask_id)?.ok_or_else(|| {
                    CoreError::NotFound(format!("no subtask {subtask_id}"))
                })?;
                let task = fetch_task(tx.conn(), &sub.task_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no task {}", sub.task_id)))?;
                if task.status == "cancelled" {
                    return Err(CoreError::Invalid(
                        "the task is cancelled; its subtasks cannot be retried".to_string(),
                    ));
                }
                if task.branch.is_some() && task.worktree_path.is_none() {
                    return Err(CoreError::Invalid(
                        "the task's worktree was removed; create a new task instead of retrying"
                            .to_string(),
                    ));
                }
                if sub.status == "running" {
                    return Err(CoreError::Invalid(
                        "subtask is running; pause or cancel the task to stop it first".to_string(),
                    ));
                }
                if sub.status == "pending" || sub.status == "ready" {
                    return Err(CoreError::Invalid(format!(
                        "subtask is already {}",
                        sub.status
                    )));
                }
                if sub.status == "cancelled" {
                    return Err(CoreError::Invalid(
                        "subtask is cancelled".to_string(),
                    ));
                }
                let note = if note.is_none() && sub.status == "interrupted" {
                    Some(RESUME_NOTE.to_string())
                } else {
                    note
                };
                tx.conn().execute(
                    "UPDATE subtasks SET status = 'ready', note = ?1, result = NULL, last_error = NULL, updated_at = ?2,
                         retry_base_rowid = COALESCE((SELECT max(rowid) FROM attempts WHERE subtask_id = ?3), 0)
                     WHERE id = ?3",
                    params![note, now, subtask_id],
                )?;
                // 任务已完成、失败或等待合并后又要求返工：重新打开任务。暂停中的任务保持暂停。
                let task_id = sub.task_id.clone();
                tx.conn().execute(
                    "UPDATE tasks SET merge_error = NULL, updated_at = ?1 WHERE id = ?2",
                    params![now, task_id],
                )?;
                let reopened = tx.conn().execute(
                    "UPDATE tasks SET status = 'active', updated_at = ?1 WHERE id = ?2 AND status IN ('done', 'failed', 'awaiting_merge')",
                    params![now, task_id],
                )?;
                let reopened = reopened > 0;
                let updated = fetch_subtask(tx.conn(), subtask_id)?.expect("just updated");
                tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                if reopened || task.merge_error.is_some() {
                    let task = fetch_task(tx.conn(), &task_id)?.expect("task exists");
                    tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                }
                Ok(updated)
            })
            .map_err(core_err)?;
        to_value(SubtaskResult {
            subtask: updated,
            task: None,
        })
    }

    pub fn subtasks_retry(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskRetryParams = parse(params)?;
        let note = params
            .note
            .map(|note| note.trim().to_string())
            .filter(|note| !note.is_empty());
        self.retry_subtask(&params.subtask_id, note)
    }

    pub fn subtasks_send(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskSendParams = parse(params)?;
        let message = params.message.trim().to_string();
        if message.is_empty() {
            return Err(invalid("message is empty"));
        }
        self.retry_subtask(&params.subtask_id, Some(message))
    }

    // ── 调度器 ──────────────────────────────────────────────────────

    /// 20 分钟没有 worker 事件告警，60 分钟取消 worker。
    fn monitor_stalls(&self) {
        let warn_secs = self.setting_usize("limits.stall_warn_secs", 1200, 1, 86_400) as u64;
        let kill_secs = self.setting_usize("limits.stall_kill_secs", 3600, 1, 7 * 86_400) as u64;
        let entries = {
            let runs = self.runs.lock().unwrap_or_else(|error| error.into_inner());
            runs.iter()
                .map(|(subtask_id, entry)| {
                    (
                        subtask_id.clone(),
                        entry.task_id.clone(),
                        entry.progress.clone(),
                        entry.cancel.clone(),
                    )
                })
                .collect::<Vec<_>>()
        };
        for (subtask_id, task_id, progress, cancel) in entries {
            let (warn_now, kill_now, idle) = {
                let mut progress = progress.lock().unwrap_or_else(|error| error.into_inner());
                let idle = progress.last.elapsed().as_secs();
                let warn_now = !progress.warned && idle >= warn_secs && !progress.stalled;
                if warn_now {
                    progress.warned = true;
                }
                let kill_now = !progress.stalled && idle >= kill_secs;
                if kill_now {
                    progress.stalled = true;
                }
                (warn_now, kill_now, idle)
            };
            if warn_now {
                self.emit_worker(
                    &task_id,
                    &subtask_id,
                    KIND_STALL_WARNING,
                    json!({ "phase": "warning", "idle_secs": idle, "limit_secs": warn_secs }),
                );
                self.notify_lead(format!(
                    "[系统事件] 子任务 {subtask_id}（任务 {task_id}）已经 {idle} 秒没有新事件（告警阈值 {warn_secs} 秒）。如果它还在推进可以忽略；到 {kill_secs} 秒没有进展会被中止。"
                ));
            }
            if kill_now {
                self.emit_worker(
                    &task_id,
                    &subtask_id,
                    KIND_STALL_WARNING,
                    json!({ "phase": "killed", "idle_secs": idle, "limit_secs": kill_secs }),
                );
                self.notify_lead(format!(
                    "[系统事件] 子任务 {subtask_id}（任务 {task_id}）停滞超过 {kill_secs} 秒，已中止 worker；失败重试次数用尽后你会收到 subtask.failed。"
                ));
                cancel.cancel();
            }
        }
    }

    fn notify_lead(&self, text: String) {
        if self.lead.backend_id() != "stub" {
            self.lead.notify(text);
        }
    }

    /// 任务 token 预算用完时暂停任务，等用户提高预算后再恢复。
    fn enforce_task_budgets(&self) {
        let limit = self.task_token_budget_limit();
        if limit <= 0 {
            return;
        }
        let over = self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT t.id FROM tasks t
                 WHERE t.status = 'active'
                   AND (SELECT COALESCE(SUM(a.tokens), 0) FROM attempts a
                        JOIN subtasks s ON s.id = a.subtask_id WHERE s.task_id = t.id) >= ?1",
            )?;
            let rows = stmt.query_map(params![limit], |row| row.get::<_, String>(0))?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        });
        let Ok(task_ids) = over else {
            return;
        };
        for task_id in task_ids {
            self.db.with(|conn| {
                conn.execute(
                    "UPDATE tasks SET status = 'paused', updated_at = ?1 WHERE id = ?2 AND status = 'active'",
                    params![now_ms(), task_id],
                )?;
                Ok(())
            })
            .ok();
            if let Ok(Some(task)) = self.db.with(|conn| fetch_task(conn, &task_id)) {
                self.emit_task(&task);
            }
            self.events
                .append_full(
                    KIND_BUDGET_EXCEEDED,
                    Some(&task_id),
                    None,
                    json!({ "scope": "task", "limit": limit }),
                )
                .ok();
            self.notify_lead(format!(
                "[系统事件] 任务 {task_id} 达到了任务 token 预算（{limit}），已被暂停。请告诉用户提高 budget.task_tokens 后再恢复任务，或调整计划。"
            ));
        }
    }

    /// 任务 token 预算：优先用设置 `budget.task_tokens`，否则用本地令牌代理
    /// 的默认预算（R1 开发网关）。
    fn task_token_budget_limit(&self) -> i64 {
        let setting = self.setting_usize("budget.task_tokens", 0, 0, 1_000_000_000) as i64;
        if setting > 0 {
            setting
        } else {
            self.token_broker
                .as_ref()
                .map(|broker| broker.task_budget_default() as i64)
                .unwrap_or(0)
        }
    }

    fn task_token_spent(&self, task_id: &str) -> i64 {
        self.db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT COALESCE(SUM(a.tokens), 0) FROM attempts a
                     JOIN subtasks s ON s.id = a.subtask_id WHERE s.task_id = ?1",
                    params![task_id],
                    |row| row.get::<_, i64>(0),
                )?)
            })
            .unwrap_or(0)
    }

    fn daily_budget_exceeded(&self) -> bool {
        let limit = self.setting_usize("budget.daily_tokens", 0, 0, 1_000_000_000) as i64;
        if limit <= 0 {
            return false;
        }
        use chrono::{Local, TimeZone};
        let start = Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|naive| Local.from_local_datetime(&naive).single())
            .map(|time| time.timestamp_millis())
            .unwrap_or(now_ms() - 86_400_000);
        let used: i64 = self
            .db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT COALESCE(SUM(tokens), 0) FROM attempts WHERE started_at >= ?1",
                    params![start],
                    |row| row.get(0),
                )?)
            })
            .unwrap_or(0);
        if used < limit {
            return false;
        }
        let should_notify = {
            let mut guard = self
                .budget_warned_at
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            let due = guard.is_none_or(|at| at.elapsed() >= Duration::from_secs(600));
            if due {
                *guard = Some(Instant::now());
            }
            due
        };
        if should_notify {
            self.events
                .append(
                    KIND_BUDGET_EXCEEDED,
                    json!({ "scope": "daily", "tokens": used, "limit": limit }),
                )
                .ok();
            self.notify_lead(format!(
                "[系统事件] 今天的 token 预算已用完（{used}/{limit}），新的子任务暂停派发。可以告诉用户等到明天，或提高 budget.daily_tokens。"
            ));
        }
        true
    }

    async fn tick(self: &Arc<Self>) {
        self.monitor_stalls();
        self.enforce_task_budgets();
        if self.daily_budget_exceeded() {
            return;
        }
        if let Err(error) = self.promote_ready() {
            tracing::warn!("cannot promote pending subtasks: {error}");
            return;
        }
        self.request_step_approvals();
        let max_parallel =
            self.setting_usize("limits.max_parallel_workers", DEFAULT_MAX_PARALLEL, 1, 16);
        let running = match self.count_running() {
            Ok(running) => running,
            Err(error) => {
                tracing::warn!("cannot count running subtasks: {error}");
                return;
            }
        };
        if running >= max_parallel {
            return;
        }
        let ready = match self.ready_subtasks() {
            Ok(ready) => ready,
            Err(error) => {
                tracing::warn!("cannot list ready subtasks: {error}");
                return;
            }
        };
        let mut slots = max_parallel - running;
        for subtask in ready {
            if slots == 0 {
                break;
            }
            // 单写者：同一个任务同时只跑一个 write 子任务。
            if subtask.kind == "write"
                && self
                    .task_has_running_write(&subtask.task_id)
                    .unwrap_or(true)
            {
                continue;
            }
            match self.mark_running(&subtask.id) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    tracing::warn!("cannot start subtask {}: {error}", subtask.id);
                    continue;
                }
            }
            slots -= 1;
            let this = self.clone();
            let subtask_id = subtask.id.clone();
            let task_id = subtask.task_id.clone();
            let cancel = CancellationToken::new();
            tokio::spawn(async move { this.run_subtask(subtask_id, task_id, cancel).await });
        }
    }

    fn approval_policy(&self) -> String {
        settings::effective(&self.db, "approval.policy")
            .ok()
            .flatten()
            .unwrap_or_else(|| "plan".to_string())
    }

    fn setting_usize(&self, key: &str, default: usize, min: usize, max: usize) -> usize {
        sujinn_core::settings::get(&self.db, key)
            .ok()
            .flatten()
            .and_then(|value| value.parse::<usize>().ok())
            .map(|value| value.clamp(min, max))
            .unwrap_or(default)
    }

    fn plan_settings(&self) -> (usize, usize) {
        (
            self.setting_usize("limits.max_bots_per_task", DEFAULT_MAX_BOTS, 1, 16),
            self.setting_usize("limits.max_subtasks_per_task", DEFAULT_MAX_SUBTASKS, 1, 50),
        )
    }

    fn max_attempts(&self) -> usize {
        self.setting_usize("limits.max_attempts", DEFAULT_MAX_ATTEMPTS, 1, 10)
    }

    fn spec_path(&self, task_id: &str) -> std::path::PathBuf {
        self.paths.home.join("tasks").join(task_id).join("spec.md")
    }

    fn write_spec(&self, task_id: &str, spec: &str) -> sujinn_core::Result<()> {
        let dir = self.paths.home.join("tasks").join(task_id);
        std::fs::create_dir_all(&dir)?;
        let path = dir.join("spec.md");
        std::fs::write(&path, spec)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    }

    /// 任务的最新 spec：用户可能手改过磁盘上的文件，所以优先读文件。
    fn latest_spec(&self, task: &Task) -> String {
        std::fs::read_to_string(self.spec_path(&task.id))
            .ok()
            .filter(|spec| !spec.trim().is_empty())
            .or_else(|| task.spec.clone())
            .unwrap_or_default()
    }

    /// 这个任务是否还有 worker 正在收尾。
    fn has_runs(&self, task_id: &str) -> bool {
        self.runs
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .values()
            .any(|run| run.task_id == task_id)
    }

    fn cancel_runs(&self, task_id: &str) {
        let runs = self.runs.lock().unwrap_or_else(|error| error.into_inner());
        for run in runs.values() {
            if run.task_id == task_id {
                run.cancel.cancel();
            }
        }
    }

    /// 启动时收拾上次进程留下的 running 状态：attempt 和子任务标记为 interrupted（已取消的任务标 cancelled），
    /// 并通过 `worker.interrupted` 事件与一条系统消息告诉主 Bot。
    fn recover_interrupted(&self) -> sujinn_core::Result<()> {
        let now = now_ms();
        let attempts = self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT a.id, t.status
                 FROM attempts a
                 JOIN subtasks s ON s.id = a.subtask_id
                 JOIN tasks t ON t.id = s.task_id
                 WHERE a.status = 'running'",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })?;
        for (attempt_id, task_status) in attempts {
            let (target, error) = if task_status == "cancelled" {
                (
                    "cancelled",
                    "the server restarted after the task was cancelled",
                )
            } else {
                ("interrupted", RESTART_ERROR)
            };
            self.db.with(|conn| {
                conn.execute(
                    "UPDATE attempts SET status = ?1, ended_at = ?2, error = ?3 WHERE id = ?4 AND status = 'running'",
                    params![target, now, error, attempt_id],
                )?;
                Ok(())
            })?;
        }

        let running = self.db.with(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SUBTASK_COLUMNS} FROM subtasks WHERE status = 'running' ORDER BY task_id, idx"
            ))?;
            let rows = stmt.query_map([], subtask_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })?;
        let mut notices = Vec::new();
        for subtask in running {
            let Some(task) = self.db.with(|conn| fetch_task(conn, &subtask.task_id))? else {
                continue;
            };
            let cancelled = task.status == "cancelled";
            let (target, error, reason) = if cancelled {
                (
                    "cancelled",
                    "the server restarted after the task was cancelled",
                    "cancelled",
                )
            } else {
                ("interrupted", RESTART_ERROR, "server_restart")
            };
            let changed = self.db.with(|conn| {
                Ok(conn.execute(
                    "UPDATE subtasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4 AND status = 'running'",
                    params![target, error, now, subtask.id],
                )? > 0)
            })?;
            if !changed {
                continue;
            }
            if let Some(updated) = self.db.with(|conn| fetch_subtask(conn, &subtask.id))? {
                self.emit_subtask(&updated);
            }
            self.emit_worker(
                &subtask.task_id,
                &subtask.id,
                KIND_WORKER_INTERRUPTED,
                json!({ "reason": reason, "error": error }),
            );
            if !cancelled {
                notices.push(format!(
                    "- 「{}」/「{}」（任务 {}，子任务 {}）",
                    task.title, subtask.title, task.id, subtask.id
                ));
            }
        }
        if !notices.is_empty() && self.lead.backend_id() != "stub" {
            let list = notices.into_iter().take(20).collect::<Vec<_>>().join("\n");
            self.lead.notify(format!(
                "[系统事件] 服务重启，以下子任务上次运行被中断：\n{list}\n请检查任务状态：可以调用 task_resume 让这些中断的子任务自动重试一次，或用 subtask_retry 附上说明重试；不再需要时用 task_cancel。不要重复已完成的工作。"
            ));
        }
        Ok(())
    }

    /// 依赖都完成的 pending 子任务变成 ready。
    fn promote_ready(&self) -> sujinn_core::Result<()> {
        let now = now_ms();
        let candidates = self.db.with(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SUBTASK_COLUMNS} FROM subtasks s WHERE status = 'pending' AND task_id IN (SELECT id FROM tasks WHERE status = 'active') ORDER BY idx ASC"
            ))?;
            let rows = stmt.query_map([], subtask_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })?;
        for subtask in candidates {
            let deps_done = self.db.with(|conn| {
                for dep in &subtask.depends_on {
                    let status: Option<String> = conn
                        .query_row(
                            "SELECT status FROM subtasks WHERE id = ?1",
                            params![dep],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if status.as_deref() != Some("done") {
                        return Ok(false);
                    }
                }
                Ok(true)
            })?;
            if !deps_done {
                continue;
            }
            let changed = self.db.with(|conn| {
                Ok(conn.execute(
                    "UPDATE subtasks SET status = 'ready', updated_at = ?1 WHERE id = ?2 AND status = 'pending'",
                    params![now, subtask.id],
                )? > 0)
            })?;
            if changed
                && let Some(updated) = self.db.with(|conn| fetch_subtask(conn, &subtask.id))?
            {
                self.emit_subtask(&updated);
            }
        }
        Ok(())
    }

    /// `approval.policy=step`：每个子任务第一次派发前先请用户确认。
    fn request_step_approvals(&self) {
        if self.approval_policy() != "step" {
            return;
        }
        let subtasks = match self.ready_subtasks_unapproved() {
            Ok(subtasks) => subtasks,
            Err(error) => {
                tracing::warn!("cannot list subtasks awaiting step approval: {error}");
                return;
            }
        };
        for subtask in subtasks {
            let created = self.events.transact(|tx| {
                let changed = tx.conn().execute(
                    "UPDATE subtasks SET status = 'awaiting_approval', updated_at = ?1
                     WHERE id = ?2 AND status = 'ready' AND step_approved = 0",
                    params![now_ms(), subtask.id],
                )? > 0;
                if !changed {
                    return Ok(None);
                }
                let payload = json!({
                    "task_id": subtask.task_id,
                    "subtask_id": subtask.id,
                    "title": subtask.title,
                    "description": subtask.description,
                    "acceptance": subtask.acceptance,
                    "kind": subtask.kind,
                    "bot_id": subtask.bot_id,
                });
                let approval = sujinn_core::approvals::insert_in(
                    tx.conn(),
                    "subtask_step",
                    &format!("批准子任务：{}", subtask.title),
                    Some(&format!(
                        "{}\n验收：{}",
                        subtask.description, subtask.acceptance
                    )),
                    Some(&subtask.task_id),
                    Some(&subtask.id),
                    &payload,
                )?;
                if let Some(updated) = fetch_subtask(tx.conn(), &subtask.id)? {
                    tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                }
                tx.append(KIND_APPROVAL_CREATED, json!({ "approval": approval }))?;
                Ok(Some(approval))
            });
            match created {
                Ok(Some(approval)) => self.approvals.announce(&approval),
                Ok(None) => {}
                Err(error) => tracing::warn!("cannot create a step approval: {error}"),
            }
        }
    }

    fn ready_subtasks_unapproved(&self) -> sujinn_core::Result<Vec<Subtask>> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT {SUBTASK_COLUMNS} FROM subtasks s
                 WHERE s.status = 'ready' AND s.step_approved = 0
                   AND s.task_id IN (SELECT id FROM tasks WHERE status = 'active')
                 ORDER BY s.task_id, s.idx"
            ))?;
            let rows = stmt.query_map([], subtask_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn count_running(&self) -> sujinn_core::Result<usize> {
        self.db.with(|conn| {
            let count: i64 = conn.query_row(
                "SELECT count(*) FROM subtasks WHERE status = 'running'",
                [],
                |row| row.get(0),
            )?;
            Ok(count as usize)
        })
    }

    fn ready_subtasks(&self) -> sujinn_core::Result<Vec<Subtask>> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.id, s.task_id, s.idx, s.title, s.description, s.acceptance, s.bot_id, s.kind, s.depends_on, s.status, s.result, s.note, s.last_error, s.created_at, s.updated_at
                 FROM subtasks s JOIN tasks t ON t.id = s.task_id
                 WHERE s.status = 'ready' AND t.status = 'active'
                 ORDER BY t.created_at ASC, s.idx ASC",
            )?;
            let rows = stmt.query_map([], subtask_from_row)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    fn task_has_running_write(&self, task_id: &str) -> sujinn_core::Result<bool> {
        self.db.with(|conn| {
            let count: i64 = conn.query_row(
                "SELECT count(*) FROM subtasks WHERE task_id = ?1 AND status = 'running' AND kind = 'write'",
                params![task_id],
                |row| row.get(0),
            )?;
            Ok(count > 0)
        })
    }

    /// 把 ready 标成 running（条件更新，失败说明被别处改了）。
    fn mark_running(&self, subtask_id: &str) -> sujinn_core::Result<bool> {
        let now = now_ms();
        let changed = self.db.with(|conn| {
            Ok(conn.execute(
                "UPDATE subtasks SET status = 'running', last_error = NULL, result = NULL, updated_at = ?1
                 WHERE id = ?2 AND status = 'ready'
                   AND EXISTS (SELECT 1 FROM tasks WHERE id = subtasks.task_id AND status = 'active')",
                params![now, subtask_id],
            )? > 0)
        })?;
        if changed && let Some(subtask) = self.db.with(|conn| fetch_subtask(conn, subtask_id))? {
            self.emit_subtask(&subtask);
        }
        Ok(changed)
    }

    fn emit_subtask(&self, subtask: &Subtask) {
        let _ = self.events.append_full(
            KIND_SUBTASK_UPDATED,
            Some(&subtask.task_id),
            Some(&subtask.id),
            json!({ "subtask": subtask }),
        );
    }

    fn emit_worker(&self, task_id: &str, subtask_id: &str, kind: &str, data: Value) {
        let _ = self
            .events
            .append_full(kind, Some(task_id), Some(subtask_id), data);
    }

    // ── 执行一个子任务 ───────────────────────────────────────────────

    async fn run_subtask(
        self: Arc<Self>,
        subtask_id: String,
        task_id: String,
        cancel: CancellationToken,
    ) {
        let (_guard, progress) =
            RunGuard::register(self.runs.clone(), &subtask_id, &task_id, cancel.clone());
        let now = now_ms();
        let loaded = self.db.with(|conn| {
            let Some(subtask) = fetch_subtask(conn, &subtask_id)? else {
                return Ok(None);
            };
            let Some(task) = fetch_task(conn, &subtask.task_id)? else {
                return Ok(None);
            };
            let bot = fetch_bot(conn, &subtask.bot_id)?;
            // 续接这个子任务上一次的会话。
            let prior_session: Option<String> = conn
                .query_row(
                    "SELECT session_id FROM attempts WHERE subtask_id = ?1 ORDER BY started_at DESC, rowid DESC LIMIT 1",
                    params![subtask_id],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten();
            let note: Option<String> = conn.query_row(
                "SELECT note FROM subtasks WHERE id = ?1",
                params![subtask_id],
                |row| row.get(0),
            )?;
            Ok(Some((subtask, task, bot, prior_session, note)))
        });
        let (subtask, mut task, bot, prior_session, note) = match loaded {
            Ok(Some(value)) => value,
            Ok(None) => {
                tracing::warn!("subtask {subtask_id} vanished before it could run");
                return;
            }
            Err(error) => {
                tracing::warn!("cannot load subtask {subtask_id}: {error}");
                return;
            }
        };
        let Some(bot) = bot else {
            self.fail_subtask(
                &task.id,
                &subtask.id,
                &uuid::Uuid::new_v4().to_string(),
                None,
                format!("the bot {} no longer exists", subtask.bot_id),
            )
            .await;
            return;
        };
        // 派发时读磁盘上的 spec：用户可能刚手改过。
        task.spec = Some(self.latest_spec(&task));
        if let Some(worktree) = &task.worktree_path
            && let Err(error) = self.sync_spec_to_worktree(
                std::path::Path::new(worktree),
                task.spec.as_deref().unwrap_or(""),
            )
        {
            tracing::warn!("cannot sync the spec into worktree {worktree}: {error}");
        }
        // 暂停/取消和调度可能在同一瞬间发生：还没开始就把这次运行收掉。
        if cancel.is_cancelled() || task.status != "active" {
            let (target, error) = if task.status == "cancelled" {
                ("cancelled", CANCEL_ERROR)
            } else {
                ("interrupted", PAUSE_ERROR)
            };
            self.abandon_unstarted(&task.id, &subtask.id, target, error);
            return;
        }

        if self.token_broker.is_some() {
            let limit = self.task_token_budget_limit();
            if limit > 0 && self.task_token_spent(&task.id) >= limit {
                self.enforce_task_budgets();
                tracing::warn!(
                    task = %task.id,
                    limit,
                    "task token budget is exhausted before starting the worker"
                );
                return;
            }
        }

        let attempt_id = uuid::Uuid::new_v4().to_string();
        if let Err(error) = self.db.with(|conn| {
            conn.execute(
                "INSERT INTO attempts (id, subtask_id, bot_id, session_id, status, started_at) VALUES (?1, ?2, ?3, ?4, 'running', ?5)",
                params![attempt_id, subtask.id, bot.id, prior_session, now],
            )?;
            // 返工意见和上次的错误用一次就清掉；结果也清掉，等这次重新写。
            conn.execute(
                "UPDATE subtasks SET note = NULL, result = NULL, last_error = NULL, updated_at = ?1 WHERE id = ?2",
                params![now, subtask.id],
            )?;
            conn.execute(
                "UPDATE bots SET last_used_at = ?1 WHERE id = ?2",
                params![now, bot.id],
            )?;
            Ok(())
        }) {
            tracing::warn!("cannot record an attempt for {}: {error}", subtask.id);
            self.fail_subtask(
                &task.id,
                &subtask.id,
                &attempt_id,
                None,
                format!("cannot record the attempt: {error}"),
            )
            .await;
            return;
        }

        let Some(adapter) = self.adapters.get(&bot.backend) else {
            self.fail_subtask(
                &task.id,
                &subtask.id,
                &attempt_id,
                None,
                format!("no adapter for backend {}", bot.backend),
            )
            .await;
            return;
        };

        let work_dir = task_work_dir(&task);
        let tool_mcp = if adapter.id() == "dsh" {
            match worker_tools_mcp(&work_dir) {
                Some(config) => vec![config],
                None => {
                    self.fail_subtask(
                        &task.id,
                        &subtask.id,
                        &attempt_id,
                        None,
                        "sujinn-tools-mcp is not configured".to_string(),
                    )
                    .await;
                    return;
                }
            }
        } else {
            Vec::new()
        };
        let memory_query = format!(
            "{} {} {} {}",
            task.title, task.goal, subtask.title, subtask.description
        );
        let memory_context = match self.memory.worker_context(&memory_query).await {
            Ok(context) => context,
            Err(error) => {
                tracing::warn!("cannot build the worker memory context: {error}");
                String::new()
            }
        };
        let mut prompt = worker_prompt(&task, &subtask, note.as_deref(), &work_dir);
        if !memory_context.is_empty() {
            prompt = format!("{memory_context}\n\n{prompt}");
        }
        let mut task_token: Option<MintedToken> = None;
        if let Some(broker) = &self.token_broker {
            let limit = self.task_token_budget_limit();
            let spent = self.task_token_spent(&task.id);
            let budget = limit.saturating_sub(spent) as u64;
            if budget == 0 {
                self.fail_subtask(
                    &task.id,
                    &subtask.id,
                    &attempt_id,
                    None,
                    "task token budget is exhausted".to_string(),
                )
                .await;
                return;
            }
            match broker.mint(&task.id, "worker", budget).await {
                Ok(token) => {
                    tracing::info!(
                        task = %task.id,
                        budget_tokens = token.budget_tokens,
                        "minted worker task token"
                    );
                    task_token = Some(token);
                }
                Err(error) => {
                    self.fail_subtask(
                        &task.id,
                        &subtask.id,
                        &attempt_id,
                        None,
                        format!("cannot mint task token: {error}"),
                    )
                    .await;
                    return;
                }
            }
        }
        let mut worker_env = self.secrets.environment().unwrap_or_else(|error| {
            tracing::warn!("cannot read secrets for the worker: {error}");
            BTreeMap::new()
        });
        if let Some(token) = &task_token {
            // Short-lived per-task token overrides any static dev key.
            worker_env.insert("SUJINN_GATEWAY_KEY".to_string(), token.token.clone());
        }
        let request = WorkerRequest {
            bot_id: bot.id.clone(),
            subtask_id: subtask.id.clone(),
            cwd: std::path::PathBuf::from(&work_dir),
            prompt,
            system_prompt: worker_system_prompt(&bot),
            session_id: prior_session,
            permission: if bot.permission == "write" {
                Permission::Write
            } else {
                Permission::ReadOnly
            },
            model: bot.model.clone(),
            reasoning_effort: bot.reasoning_effort.clone(),
            mcp_servers: tool_mcp,
            env: worker_env,
        };
        let mut handle = match adapter.start(request).await {
            Ok(handle) => handle,
            Err(error) => {
                if let (Some(broker), Some(token)) = (&self.token_broker, &task_token) {
                    let _ = broker.revoke(&token.token_id).await;
                }
                self.fail_subtask(
                    &task.id,
                    &subtask.id,
                    &attempt_id,
                    None,
                    format!("cannot start the worker: {error}"),
                )
                .await;
                return;
            }
        };

        let mut final_text = String::new();
        let mut events_open = true;
        let mut done_result = None;
        let mut cancel_requested = false;
        let mut grace_deadline: Option<tokio::time::Instant> = None;
        let fallback_deadline = tokio::time::Instant::now() + Duration::from_secs(3600);
        while done_result.is_none() {
            tokio::select! {
                biased;
                result = &mut handle.done => done_result = Some(result),
                _ = cancel.cancelled(), if !cancel_requested => {
                    cancel_requested = true;
                    handle.cancel.cancel();
                    grace_deadline = Some(tokio::time::Instant::now() + CANCEL_GRACE);
                }
                event = handle.events.recv(), if events_open => match event {
                    Some(event) => self.forward_worker_event(&task.id, &subtask.id, &attempt_id, event, &mut final_text, &progress),
                    None => events_open = false,
                },
                _ = tokio::time::sleep_until(grace_deadline.unwrap_or(fallback_deadline)), if grace_deadline.is_some() => {
                    tracing::warn!("the worker for subtask {} did not stop after cancellation", subtask.id);
                    break;
                },
            }
        }
        while let Ok(event) = handle.events.try_recv() {
            self.forward_worker_event(
                &task.id,
                &subtask.id,
                &attempt_id,
                event,
                &mut final_text,
                &progress,
            );
        }
        let result_session = done_result.as_ref().and_then(|result| match result {
            Ok(result) => Some(result.session_id.clone()).filter(|id| !id.is_empty()),
            Err(_) => None,
        });
        if let Some(Ok(result)) = &done_result
            && final_text.is_empty()
        {
            final_text = result.final_text.clone();
        }
        if let (Some(broker), Some(token)) = (&self.token_broker, &task_token) {
            match broker.status(&token.token).await {
                Ok(status) => {
                    tracing::info!(
                        spent_tokens = status.spent_tokens,
                        remaining_tokens = status.remaining_tokens,
                        valid = status.valid,
                        "settled worker task token"
                    );
                    if let Err(error) = self.db.with(|conn| {
                        conn.execute(
                            "UPDATE attempts SET tokens = MAX(tokens, ?1) WHERE id = ?2",
                            params![status.spent_tokens as i64, attempt_id],
                        )?;
                        Ok(())
                    }) {
                        tracing::warn!("cannot store task token usage: {error}");
                    }
                }
                Err(error) => tracing::warn!("cannot read task token usage: {error}"),
            }
            if let Err(error) = broker.revoke(&token.token_id).await {
                tracing::warn!("cannot revoke task token: {error}");
            }
        }
        if cancel_requested || cancel.is_cancelled() {
            let stalled = progress
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .stalled;
            if stalled {
                self.fail_subtask(
                    &task.id,
                    &subtask.id,
                    &attempt_id,
                    result_session.as_deref(),
                    "worker stalled: no progress within the kill limit".to_string(),
                )
                .await;
            } else {
                self.finish_interrupted(
                    &subtask.id,
                    &attempt_id,
                    result_session.as_deref(),
                    final_text,
                )
                .await;
            }
            return;
        }

        let result = match done_result.expect("done_result is Some unless we were cancelled") {
            Ok(result) => result,
            Err(_) => {
                self.fail_subtask(
                    &task.id,
                    &subtask.id,
                    &attempt_id,
                    result_session.as_deref(),
                    "the worker task was dropped".to_string(),
                )
                .await;
                return;
            }
        };
        if final_text.is_empty() {
            final_text = result.final_text.clone();
        }

        match result.error {
            Some(error) => {
                self.fail_subtask(
                    &task.id,
                    &subtask.id,
                    &attempt_id,
                    Some(result.session_id.as_str()).filter(|id| !id.is_empty()),
                    error,
                )
                .await;
            }
            None => {
                // 等主 Bot 验收：子任务进入 awaiting_review。
                let finished_at = now_ms();
                let session = Some(result.session_id.as_str()).filter(|id| !id.is_empty());
                let changed = self.db.with(|conn| {
                    let changed = conn.execute(
                        "UPDATE subtasks SET status = 'awaiting_review', result = ?1, last_error = NULL, updated_at = ?2
                         WHERE id = ?3 AND status = 'running'
                           AND EXISTS (SELECT 1 FROM tasks WHERE id = subtasks.task_id AND status = 'active')",
                        params![final_text, finished_at, subtask.id],
                    )? > 0;
                    if changed {
                        conn.execute(
                            "UPDATE attempts SET status = 'done', ended_at = ?1, final_text = ?2, error = NULL,
                                 session_id = COALESCE(?3, session_id)
                             WHERE id = ?4",
                            params![finished_at, final_text, session, attempt_id],
                        )?;
                    }
                    Ok(changed)
                });
                match changed {
                    Ok(true) => {
                        if let Ok(Some(updated)) =
                            self.db.with(|conn| fetch_subtask(conn, &subtask.id))
                        {
                            self.emit_subtask(&updated);
                        }
                        self.emit_worker(
                            &task.id,
                            &subtask.id,
                            KIND_SUBTASK_FINISHED,
                            json!({ "final_text": final_text, "bot": bot.name }),
                        );
                        if settings::effective(&self.db, "approval.auto_accept")
                            .ok()
                            .flatten()
                            .as_deref()
                            == Some("true")
                            && let Err(error) =
                                self.subtasks_accept(json!({ "subtask_id": subtask.id }))
                        {
                            tracing::warn!("cannot auto-accept subtask {}: {error:?}", subtask.id);
                        }
                        self.wake_lead_success(&task, &subtask, &bot, &final_text)
                            .await;
                    }
                    Ok(false) => {
                        // 结束的瞬间任务被暂停或取消：按中断收尾。
                        self.finish_interrupted(&subtask.id, &attempt_id, session, final_text)
                            .await;
                    }
                    Err(error) => {
                        tracing::warn!(
                            "cannot store the result of subtask {}: {error}",
                            subtask.id
                        );
                        self.finish_interrupted(&subtask.id, &attempt_id, session, final_text)
                            .await;
                    }
                }
            }
        }
    }

    fn forward_worker_event(
        &self,
        task_id: &str,
        subtask_id: &str,
        attempt_id: &str,
        event: WorkerEvent,
        final_text: &mut String,
        progress: &Arc<Mutex<RunProgress>>,
    ) {
        {
            let mut progress = progress.lock().unwrap_or_else(|error| error.into_inner());
            progress.last = Instant::now();
            if !progress.stalled {
                progress.warned = false;
            }
        }
        match event {
            WorkerEvent::Session { session_id } => {
                let _ = self.db.with(|conn| {
                    conn.execute(
                        "UPDATE attempts SET session_id = ?1 WHERE id = ?2",
                        params![session_id, attempt_id],
                    )?;
                    Ok(())
                });
            }
            WorkerEvent::Text { text } => {
                final_text.push_str(&text);
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_TEXT,
                    json!({ "text": text }),
                );
            }
            WorkerEvent::Thinking { text } => {
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_THINKING,
                    json!({ "text": text }),
                );
            }
            WorkerEvent::ToolCall {
                call_id,
                tool,
                input,
            } => {
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_TOOL_CALL,
                    json!({ "call_id": call_id, "tool": tool, "input": input }),
                );
            }
            WorkerEvent::ToolResult {
                call_id,
                status,
                result,
            } => {
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_TOOL_RESULT,
                    json!({ "call_id": call_id, "status": status, "result": result }),
                );
            }
            WorkerEvent::Status { phase } => {
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_STATUS,
                    json!({ "phase": phase }),
                );
            }
            WorkerEvent::Usage { tokens } => {
                let _ = self.db.with(|conn| {
                    Ok(conn.execute(
                        "UPDATE attempts SET tokens = MAX(tokens, ?1) WHERE id = ?2",
                        params![tokens as i64, attempt_id],
                    )? > 0)
                });
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_STATUS,
                    json!({ "phase": "usage", "tokens": tokens }),
                );
            }
            WorkerEvent::Final { text } => {
                if final_text.is_empty() {
                    *final_text = text;
                }
            }
        }
    }

    /// 子任务在 worker 起来之前就被暂停/取消：没有 attempt 可写，只更新子任务。
    fn abandon_unstarted(&self, task_id: &str, subtask_id: &str, target: &str, error: &str) {
        let now = now_ms();
        let changed = self.db.with(|conn| {
            Ok(conn.execute(
                "UPDATE subtasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4 AND status = 'running'",
                params![target, error, now, subtask_id],
            )? > 0)
        });
        match changed {
            Ok(true) => {
                if let Ok(Some(updated)) = self.db.with(|conn| fetch_subtask(conn, subtask_id)) {
                    self.emit_subtask(&updated);
                }
                self.emit_worker(
                    task_id,
                    subtask_id,
                    KIND_WORKER_INTERRUPTED,
                    json!({
                        "reason": if target == "cancelled" { "cancelled" } else { "paused" },
                        "error": error,
                    }),
                );
            }
            Ok(false) => {}
            Err(error) => tracing::warn!("cannot release subtask {subtask_id}: {error}"),
        }
    }

    /// 取消令牌触发后收尾：attempt 写成 interrupted/cancelled，子任务若还没被暂停/取消事务
    /// 改掉就在这里补上；不唤醒主 Bot。
    async fn finish_interrupted(
        &self,
        subtask_id: &str,
        attempt_id: &str,
        session_id: Option<&str>,
        final_text: String,
    ) {
        let now = now_ms();
        let Some(subtask) = self
            .db
            .with(|conn| fetch_subtask(conn, subtask_id))
            .ok()
            .flatten()
        else {
            tracing::warn!("subtask {subtask_id} vanished while being cancelled");
            return;
        };
        let task_status = self
            .db
            .with(|conn| fetch_task(conn, &subtask.task_id))
            .ok()
            .flatten()
            .map(|task| task.status)
            .unwrap_or_default();
        let (target, error, reason) = if task_status == "cancelled" {
            ("cancelled", CANCEL_ERROR, "cancelled")
        } else if task_status == "paused" {
            ("interrupted", PAUSE_ERROR, "paused")
        } else {
            ("interrupted", "worker 被取消", "interrupted")
        };
        let result = self.db.with(|conn| {
            conn.execute(
                "UPDATE attempts SET status = ?1, ended_at = ?2, final_text = ?3, error = ?4,
                     session_id = COALESCE(?5, session_id)
                 WHERE id = ?6",
                params![target, now, final_text, error, session_id, attempt_id],
            )?;
            let changed = conn.execute(
                "UPDATE subtasks SET status = ?1, last_error = ?2, updated_at = ?3 WHERE id = ?4 AND status = 'running'",
                params![target, error, now, subtask_id],
            )? > 0;
            Ok(changed)
        });
        match result {
            Ok(true) => {
                if let Ok(Some(updated)) = self.db.with(|conn| fetch_subtask(conn, subtask_id)) {
                    self.emit_subtask(&updated);
                }
            }
            Ok(false) => {}
            Err(error) => tracing::warn!("cannot record the interruption of {subtask_id}: {error}"),
        }
        self.emit_worker(
            &subtask.task_id,
            subtask_id,
            KIND_WORKER_INTERRUPTED,
            json!({ "reason": reason, "error": error }),
        );
    }

    async fn fail_subtask(
        &self,
        task_id: &str,
        subtask_id: &str,
        attempt_id: &str,
        session_id: Option<&str>,
        error: String,
    ) {
        let now = now_ms();
        let attempt_recorded = self
            .db
            .with(|conn| {
                Ok(conn.execute(
                    "UPDATE attempts SET status = 'failed', ended_at = ?1, error = ?2,
                     session_id = COALESCE(?3, session_id)
                 WHERE id = ?4",
                    params![now, error, session_id, attempt_id],
                )? > 0)
            })
            .unwrap_or(false);
        let Some(subtask) = self
            .db
            .with(|conn| fetch_subtask(conn, subtask_id))
            .ok()
            .flatten()
        else {
            tracing::warn!("subtask {subtask_id} vanished while failing");
            return;
        };
        let Some(task) = self
            .db
            .with(|conn| fetch_task(conn, task_id))
            .ok()
            .flatten()
        else {
            tracing::warn!("task {task_id} vanished while failing a subtask");
            return;
        };
        if subtask.status != "running" {
            // 暂停或取消已经先一步处理了它，不再自动重试，也不唤醒主 Bot。
            return;
        }
        if task.status != "active" {
            // Worker 失败时任务已经被预算闸门暂停/取消：不能把子任务永远留在
            // running（否则恢复任务后调度器也看不到它）。按中断收尾。
            self.finish_interrupted(subtask_id, attempt_id, session_id, String::new())
                .await;
            return;
        }
        let failed_count: i64 = match self.db.with(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM attempts
                 WHERE subtask_id = ?1 AND status = 'failed'
                   AND rowid > COALESCE((SELECT retry_base_rowid FROM subtasks WHERE id = ?1), 0)",
                params![subtask_id],
                |row| row.get(0),
            )?)
        }) {
            Ok(count) => count,
            Err(error) => {
                tracing::warn!("cannot count failed attempts for {subtask_id}: {error}");
                return;
            }
        };
        if attempt_recorded && (failed_count as usize) < self.max_attempts() {
            // 自动重试：续接同一会话，下次派发时把错误附在提示词里。
            let note =
                format!("上次执行失败：{error}\n请先检查当前工作区的状态，修复后继续完成原任务。");
            let changed = self.db.with(|conn| {
                Ok(conn.execute(
                    "UPDATE subtasks SET status = 'ready', note = ?1, last_error = ?2, result = NULL,
                         updated_at = ?3
                     WHERE id = ?4 AND status = 'running'
                       AND EXISTS (SELECT 1 FROM tasks WHERE id = subtasks.task_id AND status = 'active')",
                    params![note, error, now, subtask_id],
                )? > 0)
            });
            if let Ok(true) = changed
                && let Ok(Some(updated)) = self.db.with(|conn| fetch_subtask(conn, subtask_id))
            {
                self.emit_subtask(&updated);
            }
            return;
        }

        // 自动重试耗尽：子任务失败，必要时整个任务也标记为 failed。
        let changed = self.db.with(|conn| {
            Ok(conn.execute(
                "UPDATE subtasks SET status = 'failed', last_error = ?1, updated_at = ?2
                 WHERE id = ?3 AND status = 'running'
                   AND EXISTS (SELECT 1 FROM tasks WHERE id = subtasks.task_id AND status = 'active')",
                params![error, now, subtask_id],
            )? > 0)
        });
        if !matches!(changed, Ok(true)) {
            return;
        }
        if let Ok(Some(updated)) = self.db.with(|conn| fetch_subtask(conn, subtask_id)) {
            self.emit_subtask(&updated);
        }
        self.emit_worker(
            task_id,
            subtask_id,
            KIND_SUBTASK_FAILED,
            json!({ "error": error, "attempts": failed_count }),
        );
        let task_failed_now = self.db.with(|conn| {
            Ok(conn.execute(
                "UPDATE tasks SET status = 'failed', updated_at = ?1
                 WHERE id = ?2 AND status = 'active'
                   AND EXISTS (SELECT 1 FROM subtasks WHERE task_id = ?2 AND status = 'failed')
                   AND NOT EXISTS (
                       SELECT 1 FROM subtasks
                       WHERE task_id = ?2 AND status IN ('ready', 'running', 'awaiting_review', 'interrupted')
                   )",
                params![now, task_id],
            )? > 0)
        });
        let task_failed_now = matches!(task_failed_now, Ok(true));
        if task_failed_now && let Ok(Some(updated)) = self.db.with(|conn| fetch_task(conn, task_id))
        {
            self.emit_task(&updated);
        }
        if let (Ok(Some(task)), Ok(Some(subtask)), Ok(Some(bot))) = (
            self.db.with(|conn| fetch_task(conn, task_id)),
            self.db.with(|conn| fetch_subtask(conn, subtask_id)),
            self.db.with(|conn| fetch_bot(conn, &subtask.bot_id)),
        ) {
            self.wake_lead_failure(&task, &subtask, &bot, &error, task_failed_now)
                .await;
        }
    }

    fn emit_task(&self, task: &Task) {
        let _ = self.events.append_full(
            KIND_TASK_UPDATED,
            Some(&task.id),
            None,
            json!({ "task": task }),
        );
    }

    async fn wake_lead_failure(
        &self,
        task: &Task,
        subtask: &Subtask,
        bot: &Bot,
        error: &str,
        task_failed: bool,
    ) {
        // 主 Bot 是 stub 时没有编排工具，唤醒了也做不了什么。
        if self.lead.backend_id() == "stub" {
            return;
        }
        let state = if task_failed {
            "failed（自动重试已耗尽，任务没有可继续的子任务）"
        } else {
            task.status.as_str()
        };
        self.lead.notify(format!(
            "[系统事件] 子任务「{}」（{}）执行失败（自动重试已耗尽或无法重试）。\n任务：{}（状态：{}）\n执行 Bot：{}\n错误：{}\n请决定：用 subtask_retry 附上新的说明重试，或用 task_update_plan 重新规划；不再需要时用 task_cancel；也可以向用户说明失败原因。",
            subtask.title, subtask.id, task.title, state, bot.name, error
        ));
    }

    async fn wake_lead_success(&self, task: &Task, subtask: &Subtask, bot: &Bot, output: &str) {
        if self.lead.backend_id() == "stub" {
            return;
        }
        let summary: String = output.chars().take(WAKE_OUTPUT_CHARS).collect();
        let diff = self.git_diff_stat(task).await;
        let mut prompt = format!(
            "[系统事件] 子任务「{}」（{}）已由 Bot「{}」完成。\n任务：{}\n结果摘要：\n{}\n验收标准：{}",
            subtask.title, subtask.id, bot.name, task.title, summary, subtask.acceptance
        );
        if !diff.is_empty() {
            prompt.push_str(&format!("\n改动统计（git diff --stat）：\n{diff}"));
        }
        prompt.push_str(
            "\n请检查结果是否满足验收标准：满足就调用 subtask_accept；不满足就调用 subtask_retry 并写明返工意见。",
        );
        self.lead.notify(prompt);
    }

    /// 唤醒提示词里带一份 `git diff --stat`（git 任务在 worktree 里、相对 base），
    /// 让主 Bot 判断改了什么。拿不到就省略。
    async fn git_diff_stat(&self, task: &Task) -> String {
        let work_dir = task_work_dir(task);
        let base = task
            .worktree_path
            .as_ref()
            .and_then(|_| task.base_commit.clone());
        let output = tokio::task::spawn_blocking(move || {
            workspace::worktree_diff_stat(std::path::Path::new(&work_dir), base.as_deref())
        });
        match tokio::time::timeout(Duration::from_secs(3), output).await {
            Ok(Ok(text)) => text,
            _ => String::new(),
        }
    }
}

fn worker_system_prompt(bot: &Bot) -> String {
    format!(
        "你是 sujinn 的 Bot「{}」。\n职责：{}\n{}\n\n规则：你只能在这个任务的工作区内工作；只能使用会话提供的固定 MCP 工具，不能使用任意 shell 或绕过工作区；不要执行 git commit 或 git push；完成后如实报告你做了什么、验证了什么。",
        bot.name, bot.role, bot.prompt
    )
}

/// Fixed-tool MCP for DSH workers. The command lives next to the engine in
/// the guest (or `SUJINN_TOOLS_MCP_BIN` in development).
fn worker_tools_mcp(work_dir: &str) -> Option<McpServerConfig> {
    let candidate = std::env::var_os("SUJINN_TOOLS_MCP_BIN")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("sujinn-tools-mcp")))
        });
    let command = match candidate {
        Some(path) if path.is_file() => std::fs::canonicalize(&path).unwrap_or(path),
        _ => {
            tracing::warn!(
                "sujinn-tools-mcp was not found next to sujinnd and SUJINN_TOOLS_MCP_BIN is unset"
            );
            return None;
        }
    };
    let mut args = vec!["--root".to_string(), work_dir.to_string()];
    if let Some(python) = std::env::var_os("SUJINN_PYTHON_TOOLS") {
        args.push("--python-tools".to_string());
        args.push(std::path::PathBuf::from(python).display().to_string());
    }
    Some(McpServerConfig::Stdio {
        name: "sujinn-tools".to_string(),
        command: command.display().to_string(),
        args,
        env: BTreeMap::new(),
    })
}

fn worker_prompt(task: &Task, subtask: &Subtask, note: Option<&str>, work_dir: &str) -> String {
    let mut prompt = format!(
        "[任务] {}\n目标：{}\n\n[任务规格]\n{}\n\n[子任务] {}\n{}\n\n验收标准：{}\n\n[工作区] {}\n你是{}。完成时用不超过 300 字说明：做了什么、验证结果、遗留问题。",
        task.title,
        task.goal,
        task.spec.as_deref().unwrap_or(""),
        subtask.title,
        subtask.description,
        subtask.acceptance,
        work_dir,
        if subtask.kind == "write" {
            "可写"
        } else {
            "只读"
        }
    );
    if work_dir != task.cwd {
        prompt.push_str(&format!(
            "\n\n[原始任务目录] {}\n任务在隔离 worktree 中执行，原始目录里的相对路径对应到 worktree 的同一位置。",
            task.cwd
        ));
    }
    if let Some(branch) = &task.branch {
        prompt.push_str(&format!("\n[隔离分支] {branch}"));
    }
    if task.worktree_path.is_some() {
        prompt.push_str(
            "\n[说明] 你在隔离的 git worktree 中工作；提交由服务端完成，不要执行 git commit 或 git push。任务规格也保存在工作区的 .sujinn/spec.md。",
        );
    }
    if let Some(note) = note {
        prompt.push_str(&format!("\n\n[补充要求或上次的错误]\n{note}"));
    }
    prompt
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_prompt_includes_spec_and_acceptance() {
        let task = Task {
            id: "t".into(),
            title: "加登录".into(),
            goal: "让用户能登录".into(),
            spec: Some("## 验收\n- 登录成功".into()),
            complexity: None,
            status: "active".into(),
            cwd: "/tmp/project".into(),
            project_id: Some("p".into()),
            branch: None,
            worktree_path: None,
            base_ref: None,
            base_commit: None,
            base_branch: None,
            merged_at: None,
            merge_error: None,
            branch_deleted_at: None,
            created_at: 0,
            updated_at: 0,
        };
        let subtask = Subtask {
            id: "s".into(),
            task_id: "t".into(),
            idx: 0,
            title: "写接口".into(),
            description: "实现 POST /login".into(),
            acceptance: "curl 返回 200".into(),
            bot_id: "b".into(),
            kind: "write".into(),
            depends_on: vec![],
            status: "running".into(),
            result: None,
            note: None,
            last_error: None,
            created_at: 0,
            updated_at: 0,
        };
        let prompt = worker_prompt(&task, &subtask, Some("加上限流"), "/tmp/project");
        assert!(prompt.contains("加登录"));
        assert!(prompt.contains("登录成功"));
        assert!(prompt.contains("POST /login"));
        assert!(prompt.contains("curl 返回 200"));
        assert!(prompt.contains("可写"));
        assert!(prompt.contains("加上限流"));
        assert!(prompt.contains("/tmp/project"));
        assert!(!worker_prompt(&task, &subtask, None, "/tmp/project").contains("只读"));

        let mut worktree_task = task.clone();
        worktree_task.cwd = "/repo/sub".into();
        worktree_task.branch = Some("sujinn/x".into());
        worktree_task.worktree_path = Some("/home/worktrees/wt".into());
        let prompt = worker_prompt(&worktree_task, &subtask, None, "/home/worktrees/wt");
        assert!(prompt.contains("/home/worktrees/wt"));
        assert!(prompt.contains("[原始任务目录] /repo/sub"));
        assert!(prompt.contains("[隔离分支] sujinn/x"));
        assert!(prompt.contains(".sujinn/spec.md"));
    }
}
