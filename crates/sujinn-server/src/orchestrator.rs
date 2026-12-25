//! 任务编排：Bot 注册表、任务与子任务、调度器，以及单个子任务的执行闭环。
//!
//! M3 的范围：按复杂度校验团队规模；依赖、单写者和并发上限调度；暂停/恢复/取消；
//! 失败自动重试（上限可配）与耗尽后唤醒主 Bot；崩溃恢复；任务的暂停与恢复。
//! 审批闸门、预算和 worktree 隔离在后面的里程碑。
//!
//! 关于唤醒：主 Bot 后端是 `stub` 时没有编排工具，也就不需要唤醒它。

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};
use sujinn_adapters::{Adapters, Permission, WorkerEvent, WorkerRequest};
use sujinn_core::{CoreError, Db, EventLog, Paths, now_ms};
use sujinn_proto::RpcError;
use sujinn_proto::methods::*;
use tokio_util::sync::CancellationToken;

use crate::lead::Lead;
use crate::rpc::{internal, parse, to_value};

const BOT_COLUMNS: &str = "id, name, role, description, prompt, backend, model, reasoning_effort, permission, status, created_at, last_used_at";
const TASK_COLUMNS: &str = "id, title, goal, spec, complexity, status, cwd, created_at, updated_at";
const SUBTASK_COLUMNS: &str = "id, task_id, idx, title, description, acceptance, bot_id, kind, depends_on, status, result, note, last_error, created_at, updated_at";
/// 调度器检查的间隔。
const TICK: Duration = Duration::from_millis(150);
/// 默认同时运行的子任务数。
const DEFAULT_MAX_PARALLEL: usize = 3;
/// 默认每个子任务最多尝试几次（含第一次）。
const DEFAULT_MAX_ATTEMPTS: usize = 2;
const DEFAULT_MAX_BOTS: usize = 5;
const DEFAULT_MAX_SUBTASKS: usize = 12;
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
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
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

/// 服务端里的编排器。
pub struct Orchestrator {
    paths: Paths,
    db: Arc<Db>,
    events: Arc<EventLog>,
    adapters: Arc<Adapters>,
    lead: Arc<Lead>,
    /// 正在执行的子任务，用来在暂停/取消时给它们发取消信号。
    runs: Arc<Mutex<HashMap<String, RunEntry>>>,
}

struct RunEntry {
    task_id: String,
    cancel: CancellationToken,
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
    ) -> Self {
        runs.lock()
            .unwrap_or_else(|error| error.into_inner())
            .insert(
                subtask_id.to_string(),
                RunEntry {
                    task_id: task_id.to_string(),
                    cancel,
                },
            );
        Self {
            runs,
            subtask_id: subtask_id.to_string(),
        }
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
    pub fn spawn(
        paths: Paths,
        db: Arc<Db>,
        events: Arc<EventLog>,
        adapters: Arc<Adapters>,
        lead: Arc<Lead>,
    ) -> Arc<Self> {
        let orchestrator = Arc::new(Self {
            paths,
            db,
            events,
            adapters,
            lead,
            runs: Arc::new(Mutex::new(HashMap::new())),
        });
        if let Err(error) = orchestrator.recover_interrupted() {
            tracing::error!("cannot recover interrupted subtasks: {error}");
        }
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
        let backend = params.backend.unwrap_or_else(|| "dsh".to_string());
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

    // ── RPC：任务与子任务 ───────────────────────────────────────────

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
        let cwd = cwd_path.display().to_string();
        if params.subtasks.is_empty() {
            return Err(invalid("at least one subtask is required"));
        }
        let max_bots_setting =
            self.setting_usize("limits.max_bots_per_task", DEFAULT_MAX_BOTS, 1, 16);
        let max_subtasks_setting =
            self.setting_usize("limits.max_subtasks_per_task", DEFAULT_MAX_SUBTASKS, 1, 50);

        let task_id = uuid::Uuid::new_v4().to_string();
        let now = now_ms();
        let ids: Vec<String> = (0..params.subtasks.len())
            .map(|_| uuid::Uuid::new_v4().to_string())
            .collect();
        let spec = params.spec.clone();
        let subtasks_spec = params.subtasks.clone();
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
                    "INSERT INTO tasks (id, title, goal, spec, complexity, status, cwd, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'active', ?6, ?7, ?7)",
                    params![task_id, title, goal, spec, complexity, cwd, now],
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
                tx.append(KIND_TASK_CREATED, json!({ "task": task }))?;
                for subtask in &subtasks {
                    tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": subtask }))?;
                }
                Ok(TaskCreateResult { task, subtasks })
            })
            .map_err(core_err)?;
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
                        "active"
                    } else {
                        task.status.as_str()
                    };
                    tx.conn().execute(
                        "UPDATE tasks SET spec = ?1, complexity = ?2, status = ?3, updated_at = ?4 WHERE id = ?5",
                        params![new_spec, new_complexity, new_status, now, task.id],
                    )?;
                    if let Some(spec) = &params.spec {
                        self.write_spec(&task.id, spec.trim())?;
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
                    "active" | "paused" | "failed" => {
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
                        let detail = fetch_detail(tx.conn(), &task.id)?
                            .expect("the task still exists");
                        tx.append(KIND_TASK_UPDATED, json!({ "task": detail.task.clone() }))?;
                        Ok((detail, true))
                    }
                    other => Err(CoreError::Invalid(format!(
                        "only active, paused or failed tasks can be cancelled (the task is {other})"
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

    pub fn subtasks_get(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskGetParams = parse(params)?;
        let subtask = self
            .db
            .with(|conn| {
                fetch_subtask(conn, &params.subtask_id)?
                    .ok_or_else(|| CoreError::NotFound(format!("no subtask {}", params.subtask_id)))
            })
            .map_err(core_err)?;
        to_value(SubtaskResult { subtask })
    }

    pub fn subtasks_accept(&self, params: Value) -> Result<Value, RpcError> {
        let params: SubtaskAcceptParams = parse(params)?;
        let now = now_ms();
        let updated = self
            .events
            .transact(|tx| {
                let sub = fetch_subtask(tx.conn(), &params.subtask_id)?.ok_or_else(|| {
                    CoreError::NotFound(format!("no subtask {}", params.subtask_id))
                })?;
                if sub.status == "done" {
                    // 幂等：重复验收同一次结果不算错。
                    return Ok(sub);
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
                    tx.conn().execute(
                        "UPDATE tasks SET status = 'done', updated_at = ?1 WHERE id = ?2 AND status IN ('active', 'paused')",
                        params![now, sub.task_id],
                    )?;
                    let task = fetch_task(tx.conn(), &sub.task_id)?.expect("task exists");
                    if task.status == "done" {
                        tx.append(KIND_TASK_UPDATED, json!({ "task": task.clone() }))?;
                        tx.append(KIND_TASK_ALL_DONE, json!({ "task": task }))?;
                    }
                }
                Ok(updated)
            })
            .map_err(core_err)?;
        to_value(SubtaskResult { subtask: updated })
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
                // 任务已完成或失败后又要求返工：重新打开任务。暂停中的任务保持暂停。
                let task_id = sub.task_id.clone();
                let reopened = tx.conn().execute(
                    "UPDATE tasks SET status = 'active', updated_at = ?1 WHERE id = ?2 AND status IN ('done', 'failed')",
                    params![now, task_id],
                )?;
                let reopened = reopened > 0;
                let updated = fetch_subtask(tx.conn(), subtask_id)?.expect("just updated");
                tx.append(KIND_SUBTASK_UPDATED, json!({ "subtask": updated }))?;
                if reopened {
                    let task = fetch_task(tx.conn(), &task_id)?.expect("task exists");
                    tx.append(KIND_TASK_UPDATED, json!({ "task": task }))?;
                }
                Ok(updated)
            })
            .map_err(core_err)?;
        to_value(SubtaskResult { subtask: updated })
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

    async fn tick(self: &Arc<Self>) {
        if let Err(error) = self.promote_ready() {
            tracing::warn!("cannot promote pending subtasks: {error}");
            return;
        }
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
        let _guard = RunGuard::register(self.runs.clone(), &subtask_id, &task_id, cancel.clone());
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

        let request = WorkerRequest {
            bot_id: bot.id.clone(),
            subtask_id: subtask.id.clone(),
            cwd: std::path::PathBuf::from(&task.cwd),
            prompt: worker_prompt(&task, &subtask, note.as_deref()),
            system_prompt: worker_system_prompt(&bot),
            session_id: prior_session,
            permission: if bot.permission == "write" {
                Permission::Write
            } else {
                Permission::ReadOnly
            },
            model: bot.model.clone(),
            reasoning_effort: bot.reasoning_effort.clone(),
            mcp_servers: vec![],
        };
        let mut handle = match adapter.start(request).await {
            Ok(handle) => handle,
            Err(error) => {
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
                    Some(event) => self.forward_worker_event(&task.id, &subtask.id, &attempt_id, event, &mut final_text),
                    None => events_open = false,
                },
                _ = tokio::time::sleep_until(grace_deadline.unwrap_or(fallback_deadline)), if grace_deadline.is_some() => {
                    tracing::warn!("the worker for subtask {} did not stop after cancellation", subtask.id);
                    break;
                },
            }
        }
        while let Ok(event) = handle.events.try_recv() {
            self.forward_worker_event(&task.id, &subtask.id, &attempt_id, event, &mut final_text);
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
        if cancel_requested || cancel.is_cancelled() {
            self.finish_interrupted(
                &subtask.id,
                &attempt_id,
                result_session.as_deref(),
                final_text,
            )
            .await;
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
    ) {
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
        if subtask.status != "running" || task.status != "active" {
            // 暂停或取消已经先一步处理了它，不再自动重试，也不唤醒主 Bot。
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
        let diff = self.git_diff_stat(&task.cwd).await;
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

    /// 唤醒提示词里带一份 `git diff --stat`，让主 Bot 判断改了什么。拿不到就省略。
    async fn git_diff_stat(&self, cwd: &str) -> String {
        let cwd = cwd.to_string();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new("git")
                .args(["-C", &cwd, "diff", "--stat"])
                .output()
        });
        match tokio::time::timeout(Duration::from_secs(3), output).await {
            Ok(Ok(Ok(output))) if output.status.success() => {
                String::from_utf8_lossy(&output.stdout)
                    .chars()
                    .take(1000)
                    .collect()
            }
            _ => String::new(),
        }
    }
}

fn worker_system_prompt(bot: &Bot) -> String {
    format!(
        "你是 sujinn 的 Bot「{}」。\n职责：{}\n{}\n\n规则：你只能在这个任务的工作区内工作；不要执行 git commit 或 git push；完成后如实报告你做了什么、验证了什么。",
        bot.name, bot.role, bot.prompt
    )
}

fn worker_prompt(task: &Task, subtask: &Subtask, note: Option<&str>) -> String {
    let mut prompt = format!(
        "[任务] {}\n目标：{}\n\n[任务规格]\n{}\n\n[子任务] {}\n{}\n\n验收标准：{}\n\n[工作区] {}\n你是{}。完成时用不超过 300 字说明：做了什么、验证结果、遗留问题。",
        task.title,
        task.goal,
        task.spec.as_deref().unwrap_or(""),
        subtask.title,
        subtask.description,
        subtask.acceptance,
        task.cwd,
        if subtask.kind == "write" {
            "可写"
        } else {
            "只读"
        }
    );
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
        let prompt = worker_prompt(&task, &subtask, Some("加上限流"));
        assert!(prompt.contains("加登录"));
        assert!(prompt.contains("登录成功"));
        assert!(prompt.contains("POST /login"));
        assert!(prompt.contains("curl 返回 200"));
        assert!(prompt.contains("可写"));
        assert!(prompt.contains("加上限流"));
        assert!(prompt.contains("/tmp/project"));
        assert!(!worker_prompt(&task, &subtask, None).contains("只读"));
    }
}
