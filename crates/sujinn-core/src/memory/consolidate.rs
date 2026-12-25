//! 记忆整合：每 30 条用户消息整合偏好/项目/语义；空闲 3 小时整合历史/情景/教训。
//!
//! 触发时机、提示词字段、上限和“失败不重试、只记录待整合位点”的做法来自 KiroCrew
//! <https://github.com/kirodotdev/KiroCrew> @06b10fdac486116b50dc659533d8f291f7b12937，
//! `src/kiro_crew/history_consolidation_pass.py`、`src/kiro_crew/memory.py`。
//! Copyright Amazon.com, Inc. or its affiliates. Licensed under the Apache License 2.0;
//! see `licenses/kirocrew-LICENSE.txt`.
//!
//! Changes: translated and split into two modes; the LLM call is
//! `dsh --profile headless` with a read-only permission preset and JSON-only output.
//! Rows are applied one at a time (embeddings are async), so a failure can leave
//! already-applied writes in place; dedup makes a retry safe.

use std::process::Stdio;
use std::time::Duration;

use chrono::{Local, TimeZone};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use sujinn_proto::methods::MemoryConsolidateResult;

use super::{
    CONSOLIDATION_SOURCE, META_HISTORY_CURSOR, META_LAST_ERROR, META_LAST_FAILED_AT,
    META_LAST_IDLE_AT, META_LAST_MESSAGES_AT, META_MESSAGES_CURSOR, Memory,
};
use crate::{CoreError, Result, now_ms, settings};

const DEFAULT_EVERY_MESSAGES: usize = 30;
const DEFAULT_IDLE_SECS: u64 = 3 * 60 * 60;
const DEFAULT_RETRY_SECS: u64 = 30 * 60;
const INPUT_CHARS: usize = 60_000;
const MESSAGE_MAX_CHARS: usize = 8_000;
const SEMANTIC_PROMPT_CAP: usize = 65_536;
const LESSONS_PROMPT_CAP: usize = 16_000;
const PREFERENCES_PROMPT_CAP: usize = 16_000;
const PROJECTS_PROMPT_CAP: usize = 16_000;
const MODEL_TIMEOUT_SECS: u64 = 300;
const MAX_SEMANTIC_PER_PASS: usize = 20;
const MAX_EPISODIC_PER_PASS: usize = 10;
const MAX_LESSONS_PER_PASS: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Messages,
    Idle,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Messages => "messages",
            Mode::Idle => "idle",
        }
    }
}

struct Window {
    text: String,
    last_message_id: i64,
    user_messages: usize,
    total_messages: usize,
}

impl Memory {
    /// 后台循环每次调用。满足条件时运行一次整合；任何失败只记日志和元数据。
    pub async fn tick(&self) {
        let due = match self.due_mode() {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!("cannot check memory consolidation: {error}");
                return;
            }
        };
        let Some(mode) = due else {
            return;
        };
        match self.run_consolidation(mode).await {
            Ok(result) if result.ran => tracing::info!(
                mode = result.mode,
                semantic = result.semantic_written,
                episodic = result.episodic_written,
                lessons = result.lessons_written,
                "memory consolidation finished"
            ),
            Ok(result) => tracing::debug!(
                "memory consolidation skipped: {}",
                result.reason.unwrap_or_default()
            ),
            Err(error) => tracing::warn!("memory consolidation failed: {error}"),
        }
    }

    /// `memory.consolidate` RPC。`mode` 省略或 `auto` 时按触发条件检查；
    /// `messages`/`idle` 是手动强制（仍需有待整合消息）。
    pub async fn consolidate(&self, mode: Option<&str>) -> Result<MemoryConsolidateResult> {
        let mode = mode.map(str::trim).unwrap_or("auto");
        let chosen = match mode {
            "auto" | "" => match self.due_mode()? {
                Some(mode) => mode,
                None => {
                    return Ok(MemoryConsolidateResult {
                        mode: "auto".to_string(),
                        ran: false,
                        reason: Some("没有到触发条件的待整合消息".to_string()),
                        semantic_written: 0,
                        episodic_written: 0,
                        lessons_written: 0,
                        history_entry: None,
                    });
                }
            },
            "messages" => Mode::Messages,
            "idle" => Mode::Idle,
            other => {
                return Err(CoreError::Invalid(format!(
                    "mode must be auto, messages or idle (got {other})"
                )));
            }
        };
        self.run_consolidation(chosen).await
    }

    fn setting_usize(&self, key: &str, default: usize, min: usize, max: usize) -> usize {
        settings::get(&self.db, key)
            .ok()
            .flatten()
            .and_then(|value| value.parse::<usize>().ok())
            .map(|value| value.clamp(min, max))
            .unwrap_or(default)
    }

    /// 当前是否到触发条件；返回该跑的 mode。长时间失败后有一个退避窗口。
    fn due_mode(&self) -> Result<Option<Mode>> {
        if let Some(failed_at) = self
            .get_meta(META_LAST_FAILED_AT)
            .and_then(|value| value.parse::<i64>().ok())
            && failed_at > 0
        {
            let retry = self.setting_usize(
                "memory.consolidation_retry_secs",
                DEFAULT_RETRY_SECS as usize,
                0,
                86_400,
            ) as i64;
            if now_ms() - failed_at < retry * 1_000 {
                return Ok(None);
            }
        }
        let every = self.setting_usize(
            "memory.consolidate_every_messages",
            DEFAULT_EVERY_MESSAGES,
            1,
            1_000,
        ) as i64;
        let messages_cursor = self
            .get_meta(META_MESSAGES_CURSOR)
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let pending_user: i64 = self.db.with(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM messages WHERE id > ?1 AND role = 'user'",
                rusqlite::params![messages_cursor],
                |row| row.get(0),
            )?)
        })?;
        if pending_user >= every {
            return Ok(Some(Mode::Messages));
        }
        let idle_secs = self.setting_usize(
            "memory.idle_consolidate_secs",
            DEFAULT_IDLE_SECS as usize,
            0,
            30 * 86_400,
        ) as i64;
        let history_cursor = self
            .get_meta(META_HISTORY_CURSOR)
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let (pending, last_ts) = self.db.with(|conn| {
            let pending: i64 = conn.query_row(
                "SELECT count(*) FROM messages WHERE id > ?1",
                rusqlite::params![history_cursor],
                |row| row.get(0),
            )?;
            let last: Option<i64> =
                conn.query_row("SELECT max(ts) FROM messages", [], |row| row.get(0))?;
            Ok((pending, last.unwrap_or(0)))
        })?;
        if pending > 0 && last_ts > 0 && now_ms() - last_ts >= idle_secs * 1_000 {
            return Ok(Some(Mode::Idle));
        }
        Ok(None)
    }

    async fn run_consolidation(&self, mode: Mode) -> Result<MemoryConsolidateResult> {
        let Ok(_guard) = self.consolidation_lock.try_lock() else {
            return Ok(MemoryConsolidateResult {
                mode: mode.as_str().to_string(),
                ran: false,
                reason: Some("已经有一次整合在运行".to_string()),
                semantic_written: 0,
                episodic_written: 0,
                lessons_written: 0,
                history_entry: None,
            });
        };
        let cursor_key = match mode {
            Mode::Messages => META_MESSAGES_CURSOR,
            Mode::Idle => META_HISTORY_CURSOR,
        };
        let cursor = self
            .get_meta(cursor_key)
            .and_then(|value| value.parse::<i64>().ok())
            .unwrap_or(0);
        let window = self.build_window(cursor)?;
        if window.total_messages == 0 || (mode == Mode::Messages && window.user_messages == 0) {
            return Ok(MemoryConsolidateResult {
                mode: mode.as_str().to_string(),
                ran: false,
                reason: Some("没有待整合的新消息".to_string()),
                semantic_written: 0,
                episodic_written: 0,
                lessons_written: 0,
                history_entry: None,
            });
        }
        let prompt = self.build_prompt(mode, &window)?;
        let response = match self.call_model(&prompt).await {
            Ok(response) => response,
            Err(error) => {
                self.record_failure(&error);
                return Err(CoreError::Invalid(format!("记忆整合调用失败：{error}")));
            }
        };
        let value = match parse_json_object(&response) {
            Ok(value) => value,
            Err(error) => {
                self.record_failure(&error);
                return Err(CoreError::Invalid(format!(
                    "记忆整合输出不是 JSON：{error}"
                )));
            }
        };
        let mut result = MemoryConsolidateResult {
            mode: mode.as_str().to_string(),
            ran: true,
            reason: None,
            semantic_written: 0,
            episodic_written: 0,
            lessons_written: 0,
            history_entry: None,
        };
        let applied = match mode {
            Mode::Messages => self.apply_messages(&value).await,
            Mode::Idle => self.apply_idle(&value).await,
        };
        let (semantic, episodic, lessons, history_entry) = match applied {
            Ok(counts) => counts,
            Err(error) => {
                self.record_failure(&error.to_string());
                return Err(error);
            }
        };
        result.semantic_written = semantic;
        result.episodic_written = episodic;
        result.lessons_written = lessons;
        result.history_entry = history_entry;
        self.set_meta(cursor_key, &window.last_message_id.to_string());
        let now = now_ms().to_string();
        match mode {
            Mode::Messages => self.set_meta(META_LAST_MESSAGES_AT, &now),
            Mode::Idle => self.set_meta(META_LAST_IDLE_AT, &now),
        }
        self.set_meta(META_LAST_ERROR, "");
        self.set_meta(META_LAST_FAILED_AT, "0");
        Ok(result)
    }

    fn record_failure(&self, error: &str) {
        self.set_meta(META_LAST_ERROR, error);
        self.set_meta(META_LAST_FAILED_AT, &now_ms().to_string());
    }

    fn build_window(&self, cursor: i64) -> Result<Window> {
        let rows = self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, ts, role, content FROM messages WHERE id > ?1 ORDER BY id ASC LIMIT 500",
            )?;
            let rows = stmt.query_map(rusqlite::params![cursor], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })?;
        let mut text = String::new();
        let mut last_message_id = cursor;
        let mut user_messages = 0;
        let mut total_messages = 0;
        for (id, ts, role, content) in rows {
            let role_label = if role == "user" { "USER" } else { "LEAD" };
            let timestamp = Local
                .timestamp_millis_opt(ts)
                .single()
                .map(|time| time.format("%Y-%m-%d %H:%M").to_string())
                .unwrap_or_else(|| "?".to_string());
            let content: String = content.chars().take(MESSAGE_MAX_CHARS).collect();
            let line = format!("[{timestamp}] {role_label}: {content}\n");
            if text.chars().count() + line.chars().count() > INPUT_CHARS {
                if total_messages == 0 {
                    // 超大单条消息也至少处理截断后的这一条，否则游标永远不前进。
                    let cut: String = line.chars().take(INPUT_CHARS).collect();
                    text.push_str(&cut);
                    last_message_id = id;
                    if role == "user" {
                        user_messages += 1;
                    }
                    total_messages += 1;
                }
                break;
            }
            text.push_str(&line);
            last_message_id = id;
            if role == "user" {
                user_messages += 1;
            }
            total_messages += 1;
        }
        Ok(Window {
            text,
            last_message_id,
            user_messages,
            total_messages,
        })
    }

    fn build_prompt(&self, mode: Mode, window: &Window) -> Result<String> {
        let mut parts: Vec<String> = Vec::new();
        match mode {
            Mode::Messages => {
                parts.push(
                    "You are a memory consolidation agent. Process this conversation and return a JSON object with these keys:\n\n\
                     1. \"preferences_update\": The COMPLETE updated preferences file, included ONLY if the file needs changes. Merge duplicates, keep only newest if contradicted, remove stale one-off observations. Keep '# User Preferences' header. If nothing changed, OMIT this key entirely — never echo the file back and never answer with a placeholder word like 'unchanged': the value overwrites the file, so when present it must be the full file body.\n\
                     2. \"projects_update\": The COMPLETE updated projects file, included ONLY if the file needs changes. Keep '# Active Projects' header. If nothing changed, OMIT this key entirely.\n\
                     3. \"semantic\": Array of structured facts to remember long-term. Each: {\"key\": \"<dotted.key>\", \"value\": <json_primitive>, \"confidence\": 0.0-1.0, \"delete\": false}. Keys must start with pref.*, project.*, or user.* (e.g. pref.color, user.favorite_language, project.name). confidence 1.0 = user stated, 0.8-0.9 = clearly implied, <0.8 = uncertain (rejected). value must be a JSON primitive (string, number or boolean) — NOT objects or arrays. Each value is at most 2000 characters. Check Current Semantic Memory below: if a key already covers the same topic, UPDATE that key instead of creating a new one; do NOT create near-duplicate keys. Set \"delete\": true to remove a stale or invalidated key. Max 20 items."
                        .to_string(),
                );
                let prefs = self.files.read_preferences()?;
                parts.push(format!(
                    "## Current Preferences\n{}",
                    truncate_prompt(prefs.trim(), PREFERENCES_PROMPT_CAP)
                ));
                let projects = self.files.read_projects()?;
                parts.push(format!(
                    "## Current Projects\n{}",
                    truncate_prompt(projects.trim(), PROJECTS_PROMPT_CAP)
                ));
                let semantic = self.semantic_prompt_table()?;
                parts.push(format!("## Current Semantic Memory\n{semantic}"));
                parts.push(format!("## Conversation to Process\n{}", window.text));
                parts.push("Respond with ONLY valid JSON, no markdown fences.".to_string());
                "preferences_update, projects_update, semantic"
            }
            Mode::Idle => {
                parts.push(
                    "You are a memory consolidation agent. Process this conversation and return a JSON object with these keys:\n\n\
                     1. \"history_entry\": A concise paragraph (2-5 sentences) summarizing what happened. Use local time [YYYY-MM-DD HH:MM]. Focus on decisions, outcomes, facts. If nothing worth remembering happened (no decision, outcome or fact), return an empty string \"\" and never a placeholder such as \"No substantive conversation occurred\".\n\
                     2. \"episodic\": Array of conversation fragments worth remembering. Each: {\"text\": \"...\", \"tags\": [\"tag1\"], \"importance\": 0.0-1.0}. Rules: text 10-2000 chars, factual. importance 0.9+ = critical, 0.7-0.9 = useful, 0.5-0.7 = minor. Skip greetings/small talk. Do NOT write simple key-value facts here that belong in semantic (e.g. 'Favorite color: blue'). Episodic is for events, decisions, and context — not for duplicating semantic facts. Max 10 items.\n\
                     3. \"lessons\": Array of corrections the user taught (e.g. \"no, do X\", \"always Y\", \"never Z\"). Each: {\"rule\": \"...\", \"negative\": \"...\", \"category\": \"tool|preference|knowledge\"}. Max 10 items. IMPORTANT: Only extract lessons that the user did NOT explicitly ask to remember (those are already saved via the user-explicit path). Only extract implicit corrections the user made without saying 'remember'. If there are none, use []."
                        .to_string(),
                );
                let semantic = self.semantic_prompt_table()?;
                parts.push(format!("## Current Semantic Memory\n{semantic}"));
                let lessons = self.lessons_prompt_table()?;
                parts.push(format!("## Current Lessons\n{lessons}"));
                parts.push(format!("## Conversation to Process\n{}", window.text));
                parts.push("Respond with ONLY valid JSON, no markdown fences.".to_string());
                "history_entry, episodic, lessons"
            }
        };
        Ok(parts.join("\n\n"))
    }

    fn semantic_prompt_table(&self) -> Result<String> {
        let mut rows = self.active_semantic(false)?;
        rows.sort_by_key(|row| std::cmp::Reverse(row.updated_at));
        let mut table = serde_json::Map::new();
        let mut size = 2usize;
        let mut omitted = 0usize;
        for row in rows {
            let entry = json!({
                "value": row.value,
                "confidence": row.confidence,
            });
            let line = format!("{}: {}", row.key, entry);
            let length = line.chars().count();
            if size + length + 1 > SEMANTIC_PROMPT_CAP {
                omitted += 1;
                continue;
            }
            size += length + 1;
            table.insert(row.key, entry);
        }
        let mut text = Value::Object(table).to_string();
        if omitted > 0 {
            text.push_str(&format!(
                "\n\n(_…{omitted} more facts omitted for space; do not guess their keys._)"
            ));
        }
        Ok(text)
    }

    fn lessons_prompt_table(&self) -> Result<String> {
        let mut lines = Vec::new();
        let mut total = 0usize;
        for row in self.active_semantic(true)? {
            if !row.key.starts_with("lesson.") {
                continue;
            }
            let Some((rule, negative, category)) = Memory::lesson_fields(&row.value) else {
                continue;
            };
            let mut line = format!("- {rule}");
            if let Some(negative) = negative {
                line.push_str(&format!(" — NOT: {negative}"));
            }
            line.push_str(&format!(" [{category}]"));
            let length = line.chars().count();
            if total + length + 1 > LESSONS_PROMPT_CAP {
                break;
            }
            total += length + 1;
            lines.push(line);
        }
        Ok(if lines.is_empty() {
            "(none)".to_string()
        } else {
            lines.join("\n")
        })
    }

    async fn call_model(&self, prompt: &str) -> std::result::Result<String, String> {
        let command = std::env::var_os("SUJINN_DSH_BIN")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from("dsh"));
        let work_dir =
            std::env::temp_dir().join(format!("sujinn-consolidate-{}", uuid::Uuid::new_v4()));
        // 空目录、只读权限、无需审批：整合模型不应读写用户文件。
        std::fs::create_dir_all(&work_dir).map_err(|error| error.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&work_dir, std::fs::Permissions::from_mode(0o700));
        }
        let result = async {
            let mut child = Command::new(&command)
                .args([
                    "--profile",
                    "headless",
                    "--permission-mode",
                    "read-only",
                    "--approval-policy",
                    "never",
                    "-",
                ])
                .envs(self.secrets.environment().unwrap_or_default())
                .current_dir(&work_dir)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|error| format!("cannot start {:?}: {error}", command))?;
            if let Some(mut stdin) = child.stdin.take() {
                stdin
                    .write_all(prompt.as_bytes())
                    .await
                    .map_err(|error| format!("cannot write the prompt: {error}"))?;
                drop(stdin);
            }
            let output = tokio::time::timeout(
                Duration::from_secs(MODEL_TIMEOUT_SECS),
                child.wait_with_output(),
            )
            .await
            .map_err(|_| format!("the model did not answer within {MODEL_TIMEOUT_SECS} seconds"))?
            .map_err(|error| format!("cannot wait for the model: {error}"))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                let tail: String = stderr
                    .chars()
                    .rev()
                    .take(1_500)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                return Err(if tail.trim().is_empty() {
                    format!("the model exited with {}", output.status)
                } else {
                    format!("the model exited with {}: {}", output.status, tail.trim())
                });
            }
            Ok(String::from_utf8_lossy(&output.stdout).to_string())
        }
        .await;
        let _ = std::fs::remove_dir_all(&work_dir);
        result
    }

    async fn apply_messages(&self, value: &Value) -> Result<(usize, usize, usize, Option<String>)> {
        if let Some(preferences) = value.get("preferences_update").and_then(Value::as_str)
            && !preferences.trim().is_empty()
            && preferences.trim() != self.files.read_preferences()?.trim()
        {
            self.files.write_preferences(preferences.trim())?;
            self.emit("preferences", "updated", "preferences.md");
        }
        if let Some(projects) = value.get("projects_update").and_then(Value::as_str)
            && !projects.trim().is_empty()
            && projects.trim() != self.files.read_projects()?.trim()
        {
            self.files.write_projects(projects.trim())?;
            self.emit("projects", "updated", "projects.md");
        }
        let mut written = 0usize;
        let mut deleted = 0usize;
        if let Some(items) = value.get("semantic").and_then(Value::as_array) {
            for item in items.iter().take(MAX_SEMANTIC_PER_PASS) {
                let Some(key) = item.get("key").and_then(Value::as_str) else {
                    continue;
                };
                let delete = item.get("delete").and_then(Value::as_bool).unwrap_or(false);
                if delete {
                    let result = self.forget(&sujinn_proto::methods::MemoryForgetParams {
                        key: Some(key.to_string()),
                        id: None,
                        query: None,
                    })?;
                    deleted += result.count;
                    continue;
                }
                let Some(value) = item.get("value") else {
                    continue;
                };
                let confidence = item
                    .get("confidence")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5);
                let result = self
                    .write_semantic(key, value, Some(confidence), CONSOLIDATION_SOURCE)
                    .await?;
                if matches!(result.status.as_str(), "created" | "updated") {
                    written += 1;
                }
            }
        }
        tracing::debug!("memory consolidation deleted {deleted} semantic rows");
        Ok((written, 0, 0, None))
    }

    async fn apply_idle(&self, value: &Value) -> Result<(usize, usize, usize, Option<String>)> {
        let history_entry = value
            .get("history_entry")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(str::to_string);
        if let Some(entry) = &history_entry {
            self.files.append_history(entry, Local::now())?;
            self.emit(
                "history",
                "updated",
                &Local::now().format("%Y-%m-%d").to_string(),
            );
        }
        let mut episodic = 0usize;
        if let Some(items) = value.get("episodic").and_then(Value::as_array) {
            for item in items.iter().take(MAX_EPISODIC_PER_PASS) {
                let Some(text) = item.get("text").and_then(Value::as_str) else {
                    continue;
                };
                let tags: Vec<String> = item
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|tags| {
                        tags.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let importance = item
                    .get("importance")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5);
                if self
                    .write_episode(text, &tags, importance, CONSOLIDATION_SOURCE)
                    .await?
                    .is_some()
                {
                    episodic += 1;
                }
            }
        }
        let mut lessons = 0usize;
        if let Some(items) = value.get("lessons").and_then(Value::as_array) {
            for item in items.iter().take(MAX_LESSONS_PER_PASS) {
                let Some(rule) = item.get("rule").and_then(Value::as_str) else {
                    continue;
                };
                let negative = item.get("negative").and_then(Value::as_str);
                let category = item.get("category").and_then(Value::as_str);
                let result = self
                    .add_lesson(rule, negative, category, CONSOLIDATION_SOURCE)
                    .await?;
                if matches!(result.status.as_str(), "created" | "updated") {
                    lessons += 1;
                }
            }
        }
        Ok((0, episodic, lessons, history_entry))
    }
}

fn truncate_prompt(text: &str, cap: usize) -> String {
    if text.chars().count() <= cap {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(cap.saturating_sub(16)).collect();
        out.push_str("\n… [truncated]");
        out
    }
}

/// 从模型输出里抽出 JSON 对象；允许前后有空白和 markdown 代码围栏。
pub(crate) fn parse_json_object(output: &str) -> std::result::Result<Value, String> {
    let trimmed = output.trim();
    let trimmed = trimmed
        .strip_prefix("```json")
        .or_else(|| trimmed.strip_prefix("```"))
        .unwrap_or(trimmed);
    let trimmed = trimmed.strip_suffix("```").unwrap_or(trimmed).trim();
    let start = trimmed
        .find('{')
        .ok_or_else(|| "output contains no JSON object".to_string())?;
    let end = trimmed
        .rfind('}')
        .ok_or_else(|| "output contains no closing brace".to_string())?;
    if end < start {
        return Err("output has an invalid JSON span".to_string());
    }
    let value: Value =
        serde_json::from_str(&trimmed[start..=end]).map_err(|error| error.to_string())?;
    if !value.is_object() {
        return Err("output JSON is not an object".to_string());
    }
    Ok(value)
}

// 允许测试或未来的工具查看这些常量，而不把它们泄露给调用方。
pub const MAX_LESSONS_PER_CONSOLIDATION: usize = MAX_LESSONS_PER_PASS;
pub const MAX_EPISODIC_PER_CONSOLIDATION: usize = MAX_EPISODIC_PER_PASS;
pub const MAX_SEMANTIC_PER_CONSOLIDATION: usize = MAX_SEMANTIC_PER_PASS;
