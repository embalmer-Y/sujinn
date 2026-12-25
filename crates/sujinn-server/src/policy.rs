//! 权限请求的策略引擎：读类放行、路径限制、命令允许/拒绝列表，其余按审批策略。
//!
//! 设计 §8.3 的实现。策略引擎在 DSH ACP 的 `session/request_permission` 里被调用；
//! 需要用户确认的操作会创建一条 `permission` 审批并等它。

use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};
use sujinn_adapters::{PermissionDecider, PermissionDecision, PermissionRequest};
use sujinn_core::{Db, settings};

use crate::approval::Approvals;

/// 不需要确认的常用命令。项目可以用 `worker.allowed_commands` 追加。
const DEFAULT_ALLOWED: &[&str] = &[
    "git status",
    "git diff",
    "git log",
    "git show",
    "git branch",
    "ls",
    "cat",
    "pwd",
    "rg",
    "grep",
    "find",
    "head",
    "tail",
    "wc",
    "cargo test",
    "cargo build",
    "cargo check",
    "cargo fmt",
    "cargo clippy",
    "pnpm test",
    "pnpm build",
    "npm test",
    "npm run build",
    "pytest",
    "go test",
    "node --test",
];

/// 永远拒绝的命令片段。项目可以用 `worker.denied_commands` 追加。
const DEFAULT_DENIED: &[&str] = &[
    "rm -rf /",
    "rm -rf ~",
    "git push",
    "curl | sh",
    "curl|sh",
    "wget | sh",
    "wget|sh",
    "sudo ",
    "mkfs",
    "dd if=/dev/",
];

const PATH_KEYS: &[&str] = &[
    "path",
    "file_path",
    "filePath",
    "target",
    "dir",
    "directory",
    "from",
    "to",
    "destination",
    "source",
    "paths",
];

#[derive(Clone)]
pub struct PolicyDecider {
    db: Arc<Db>,
    approvals: Arc<Approvals>,
}

impl PolicyDecider {
    pub fn new(db: Arc<Db>, approvals: Arc<Approvals>) -> Self {
        Self { db, approvals }
    }

    fn setting(&self, key: &str) -> String {
        settings::effective(&self.db, key)
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    fn list_setting(&self, key: &str) -> Vec<String> {
        self.setting(key)
            .split([',', '\n'])
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect()
    }

    fn approval_policy(&self) -> String {
        self.setting("approval.policy")
    }

    async fn ask(&self, request: &PermissionRequest, reason: &str) -> PermissionDecision {
        let timeout: u64 = self
            .setting("approval.permission_timeout_secs")
            .parse()
            .unwrap_or(600);
        let title = format!(
            "批准操作：{}",
            request
                .title
                .clone()
                .or_else(|| request.tool.clone())
                .unwrap_or_else(|| "未知工具".to_string())
        );
        let detail = describe(request, reason);
        let payload = json!({
            "session_id": request.session_id,
            "tool": request.tool,
            "title": request.title,
            "kind": request.kind,
            "input": request.input,
            "cwd": request.cwd,
            "permission": request.permission,
        });
        let approval =
            match self
                .approvals
                .create("permission", &title, Some(&detail), None, None, &payload)
            {
                Ok(approval) => approval,
                Err(error) => {
                    tracing::warn!("cannot create a permission approval: {error}");
                    return PermissionDecision::Deny;
                }
            };
        match self.approvals.wait(&approval.id, timeout).await {
            Ok(resolved) if resolved.status == "approved" => PermissionDecision::AllowOnce,
            Ok(_) => PermissionDecision::Deny,
            Err(error) => {
                tracing::warn!(
                    "cannot wait for permission approval {}: {error}",
                    approval.id
                );
                PermissionDecision::Deny
            }
        }
    }
}

#[async_trait]
impl PermissionDecider for PolicyDecider {
    async fn decide(&self, request: &PermissionRequest) -> PermissionDecision {
        let kind = effective_kind(request);
        match kind.as_str() {
            "read" | "search" | "fetch" | "think" => {
                let paths = paths_in_input(request.input.as_ref());
                if !paths.is_empty() && !paths.iter().all(|path| path_within(&request.cwd, path)) {
                    PermissionDecision::Deny
                } else {
                    PermissionDecision::AllowOnce
                }
            }
            "edit" | "move" | "delete" => {
                if request.permission == "read-only" {
                    return PermissionDecision::Deny;
                }
                let paths = paths_in_input(request.input.as_ref());
                if paths.is_empty() {
                    return match self.approval_policy().as_str() {
                        "auto" => PermissionDecision::AllowOnce,
                        _ => {
                            self.ask(request, "无法从工具输入判断路径，需要用户确认")
                                .await
                        }
                    };
                }
                if paths.iter().all(|path| path_within(&request.cwd, path)) {
                    PermissionDecision::AllowOnce
                } else {
                    PermissionDecision::Deny
                }
            }
            "execute" => {
                let Some(command) = command_of(request.input.as_ref()) else {
                    return match self.approval_policy().as_str() {
                        "auto" => PermissionDecision::AllowOnce,
                        _ => {
                            self.ask(request, "无法从工具输入读取命令，需要用户确认")
                                .await
                        }
                    };
                };
                let command = command.trim();
                let mut denied = DEFAULT_DENIED
                    .iter()
                    .map(|item| (*item).to_string())
                    .collect::<Vec<_>>();
                denied.extend(self.list_setting("worker.denied_commands"));
                if denied
                    .iter()
                    .any(|pattern| !pattern.is_empty() && command.contains(pattern))
                {
                    return PermissionDecision::Deny;
                }
                let mut allowed = DEFAULT_ALLOWED
                    .iter()
                    .map(|item| (*item).to_string())
                    .collect::<Vec<_>>();
                allowed.extend(self.list_setting("worker.allowed_commands"));
                if !has_shell_chaining(command)
                    && allowed
                        .iter()
                        .any(|pattern| command_matches(command, pattern))
                {
                    return PermissionDecision::AllowOnce;
                }
                match self.approval_policy().as_str() {
                    "auto" => PermissionDecision::AllowOnce,
                    _ => self.ask(request, "命令不在允许列表里，需要用户确认").await,
                }
            }
            _ => match self.approval_policy().as_str() {
                "auto" => PermissionDecision::AllowOnce,
                _ => self.ask(request, "未知工具类别，需要用户确认").await,
            },
        }
    }
}

fn effective_kind(request: &PermissionRequest) -> String {
    if let Some(kind) = &request.kind {
        let lowered = kind.trim().to_lowercase();
        if !lowered.is_empty() && lowered != "other" {
            return lowered;
        }
    }
    let tool = request.tool.as_deref().unwrap_or("").to_lowercase();
    if tool.contains("web") || tool.contains("fetch") || tool.contains("search") {
        return "fetch".to_string();
    }
    if tool.contains("read")
        || tool.contains("grep")
        || tool.contains("glob")
        || tool.contains("list")
    {
        return "read".to_string();
    }
    if tool.contains("write") || tool.contains("edit") || tool.contains("patch") {
        return "edit".to_string();
    }
    if tool.contains("bash")
        || tool.contains("shell")
        || tool.contains("exec")
        || tool.contains("terminal")
    {
        return "execute".to_string();
    }
    "unknown".to_string()
}

fn command_of(input: Option<&Value>) -> Option<String> {
    let input = input?;
    for key in ["command", "cmd", "script", "code"] {
        if let Some(text) = input.get(key).and_then(Value::as_str) {
            return Some(text.to_string());
        }
    }
    None
}

fn command_matches(command: &str, pattern: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return false;
    }
    command == pattern
        || command
            .strip_prefix(pattern)
            .is_some_and(|rest| rest.starts_with(' '))
}

/// 带 shell 连接符的命令不走自动允许列表，交给审批策略。
fn has_shell_chaining(command: &str) -> bool {
    command.contains([';', '|', '`', '>', '<', '\n'])
        || command.contains("&&")
        || command.contains("||")
        || command.contains("$(")
}

fn paths_in_input(input: Option<&Value>) -> Vec<String> {
    let Some(input) = input else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect_paths(input, false, &mut out);
    out
}

fn collect_paths(value: &Value, in_paths: bool, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                let is_path_key = in_paths || PATH_KEYS.contains(&key.as_str());
                if is_path_key {
                    match child {
                        Value::String(path) => out.push(path.clone()),
                        Value::Array(items) => {
                            for item in items {
                                if let Some(path) = item.as_str() {
                                    out.push(path.to_string());
                                }
                            }
                        }
                        Value::Object(_) => collect_paths(child, true, out),
                        _ => {}
                    }
                } else {
                    collect_paths(child, false, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_paths(item, in_paths, out);
            }
        }
        _ => {}
    }
}

fn path_within(cwd: &Path, raw: &str) -> bool {
    let path = Path::new(raw);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    let Some(cwd) = normalize(cwd) else {
        return false;
    };
    let Some(path) = normalize(&path) else {
        return false;
    };
    path.starts_with(&cwd)
}

fn normalize(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    return None;
                }
            }
            Component::Normal(part) => out.push(part),
        }
    }
    Some(out)
}

fn describe(request: &PermissionRequest, reason: &str) -> String {
    let mut parts = vec![reason.to_string()];
    if let Some(cwd) = request.cwd.to_str() {
        parts.push(format!("工作区：{cwd}"));
    }
    if let Some(command) = command_of(request.input.as_ref()) {
        let command = if command.chars().count() > 500 {
            format!("{}…", command.chars().take(500).collect::<String>())
        } else {
            command
        };
        parts.push(format!("命令：{command}"));
    } else if let Some(input) = &request.input {
        let compact = input.to_string();
        let compact = if compact.chars().count() > 500 {
            format!("{}…", compact.chars().take(500).collect::<String>())
        } else {
            compact
        };
        parts.push(format!("输入：{compact}"));
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use sujinn_core::{Db, EventLog, settings};

    fn policy(policy: &str) -> PolicyDecider {
        let db = Arc::new(Db::open_in_memory().unwrap());
        settings::set(&db, "approval.policy", policy, "test").unwrap();
        let events = Arc::new(EventLog::new(db.clone()));
        let approvals = Arc::new(Approvals::new(db.clone(), events));
        PolicyDecider::new(db, approvals)
    }

    fn request(kind: &str, input: Value) -> PermissionRequest {
        PermissionRequest {
            session_id: "s1".into(),
            tool: Some("tool".into()),
            title: Some("操作".into()),
            kind: Some(kind.into()),
            input: Some(input),
            cwd: PathBuf::from("/tmp/workspace"),
            permission: "write".into(),
        }
    }

    #[tokio::test]
    async fn reads_and_safe_commands_are_allowed() {
        let policy = policy("plan");
        assert_eq!(
            policy.decide(&request("read", json!({}))).await,
            PermissionDecision::AllowOnce
        );
        assert_eq!(
            policy
                .decide(&request("execute", json!({"command": "git status"})))
                .await,
            PermissionDecision::AllowOnce
        );
        assert_eq!(
            policy
                .decide(&request("execute", json!({"command": "git push"})))
                .await,
            PermissionDecision::Deny
        );
        assert_eq!(
            policy
                .decide(&request("read", json!({"path": "../outside.txt"})))
                .await,
            PermissionDecision::Deny
        );
    }

    #[test]
    fn chained_commands_do_not_match_the_allow_list() {
        assert!(command_matches("git status", "git status"));
        assert!(command_matches("git status --short", "git status"));
        assert!(!command_matches("git status; rm file", "git status"));
        assert!(has_shell_chaining("git status; rm file"));
        assert!(has_shell_chaining("git status && echo ok"));
        assert!(!has_shell_chaining("git status --short"));
    }

    #[tokio::test]
    async fn writes_must_stay_inside_the_workspace() {
        let policy = policy("auto");
        assert_eq!(
            policy
                .decide(&request("edit", json!({"path": "src/lib.rs"})))
                .await,
            PermissionDecision::AllowOnce
        );
        assert_eq!(
            policy
                .decide(&request("edit", json!({"path": "../outside.txt"})))
                .await,
            PermissionDecision::Deny
        );
        assert_eq!(
            policy
                .decide(&request("edit", json!({"path": "/etc/passwd"})))
                .await,
            PermissionDecision::Deny
        );
    }

    #[tokio::test]
    async fn an_unanswered_permission_request_times_out_to_deny() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        settings::set(&db, "approval.policy", "plan", "test").unwrap();
        settings::set(&db, "approval.permission_timeout_secs", "1", "test").unwrap();
        let events = Arc::new(EventLog::new(db.clone()));
        let approvals = Arc::new(Approvals::new(db.clone(), events));
        let decider = PolicyDecider::new(db, approvals);
        let request = request("execute", json!({"command": "echo hi"}));
        let decision = decider.decide(&request).await;
        assert_eq!(decision, PermissionDecision::Deny);
        let expired = decider.approvals.list(Some("expired"), None, 10).unwrap();
        assert_eq!(expired.len(), 1);
    }

    #[tokio::test]
    async fn auto_allows_other_commands_but_plan_asks() {
        let auto = policy("auto");
        assert_eq!(
            auto.decide(&request("execute", json!({"command": "echo hi"})))
                .await,
            PermissionDecision::AllowOnce
        );
        let plan = policy("plan");
        let request = request("execute", json!({"command": "echo hi"}));
        let decider = plan.clone();
        let started = tokio::spawn(async move { decider.decide(&request).await });
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        // 审批已创建；用户拒绝后决策是 Deny。
        let pending = plan.approvals.list(Some("pending"), None, 10).unwrap();
        assert_eq!(pending.len(), 1);
        plan.approvals
            .resolve(&pending[0].id, false, "local", Some("不批准"))
            .unwrap();
        assert_eq!(started.await.unwrap(), PermissionDecision::Deny);
    }
}
