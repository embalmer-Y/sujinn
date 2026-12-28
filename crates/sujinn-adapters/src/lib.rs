//! Agent CLI 适配器。
//!
//! 每个适配器把一种 Agent CLI 包装成同一个接口：启动一次执行、产出统一事件、可取消。
//! 编排器只认这个接口，不关心背后是 DSH、WorkBuddy 还是测试用的 stub。
//!
//! - `StubAdapter`：测试用，不启动任何进程。
//! - `dsh::DshAdapter`：通过 ACP（`dsh --profile acp`）驱动 DeepSeek Harness。

pub mod dsh;
pub mod launch;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sujinn_proto::methods::BackendStatus;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

pub use dsh::DshAdapter;
pub use launch::DshProviderConfig;

/// worker 的权限档。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Permission {
    /// 只读：调研、评审、分析。
    ReadOnly,
    /// 可写：限制在任务工作区内。
    Write,
}

impl Permission {
    /// DSH 沙箱模式的名字。
    pub fn sandbox_mode(self) -> &'static str {
        match self {
            Permission::ReadOnly => "read-only",
            Permission::Write => "workspace-write",
        }
    }
}

/// 挂给 Agent 会话的 MCP 服务器声明。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "transport", rename_all = "kebab-case")]
pub enum McpServerConfig {
    /// 本地 stdio 服务器。`command` 必须是绝对路径（DSH ACP 的要求）。
    Stdio {
        name: String,
        command: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        env: BTreeMap<String, String>,
    },
}

/// 一次执行请求。
#[derive(Debug, Clone)]
pub struct WorkerRequest {
    pub bot_id: String,
    pub subtask_id: String,
    /// 工作目录：任务的 worktree。
    pub cwd: PathBuf,
    pub prompt: String,
    pub system_prompt: String,
    /// 续接已有会话时填会话 id。
    pub session_id: Option<String>,
    pub permission: Permission,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    /// 挂给会话的 MCP 服务器（主 Bot 用；worker 通常为空）。
    pub mcp_servers: Vec<McpServerConfig>,
    /// 只注入这个子进程的环境变量（来自文件密钥，不进入 sujinnd 自己的环境）。
    pub env: BTreeMap<String, String>,
}

/// 适配器产出的统一事件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum WorkerEvent {
    /// 会话已建立（或已恢复）。之后的事件和最终结果都属于这个会话。
    Session {
        session_id: String,
    },
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    ToolCall {
        call_id: String,
        tool: String,
        input: serde_json::Value,
    },
    ToolResult {
        call_id: String,
        status: String,
        result: String,
    },
    Status {
        phase: String,
    },
    /// 累计或近似的 token 用量；用来做任务/每日预算。
    Usage {
        tokens: u64,
    },
    Final {
        text: String,
    },
}

/// 一次执行的最终结果。
#[derive(Debug, Clone)]
pub struct WorkerResult {
    pub session_id: String,
    pub final_text: String,
    pub error: Option<String>,
}

/// 运行中的 worker。
pub struct WorkerHandle {
    pub events: mpsc::Receiver<WorkerEvent>,
    /// 触发后适配器开始取消。
    pub cancel: CancellationToken,
    pub done: oneshot::Receiver<WorkerResult>,
}

/// 一个需要决定是否允许的操作。来自 Agent CLI 的权限请求。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PermissionRequest {
    pub session_id: String,
    /// 工具名（如果有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// 工具类别，例如 `read`、`edit`、`execute`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// 工具调用的原始输入。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<serde_json::Value>,
    /// 这个 worker 的工作区（任务 worktree）；用来判断路径是否在工作区内。
    #[serde(default)]
    pub cwd: std::path::PathBuf,
    /// `read-only` 或 `write`。
    #[serde(default)]
    pub permission: String,
}

/// 权限决定的去向。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecision {
    /// 允许这一次。
    AllowOnce,
    /// 本次会话内总是允许。
    AllowSession,
    /// 拒绝。
    Deny,
}

/// 权限决策器。服务端在 M2 接入审批策略；测试和本地调试用 `AllowAll` 或 `DenyAll`。
#[async_trait]
pub trait PermissionDecider: Send + Sync {
    async fn decide(&self, request: &PermissionRequest) -> PermissionDecision;
}

/// 总是允许。
pub struct AllowAll;

#[async_trait]
impl PermissionDecider for AllowAll {
    async fn decide(&self, _request: &PermissionRequest) -> PermissionDecision {
        PermissionDecision::AllowOnce
    }
}

/// 总是拒绝。
pub struct DenyAll;

#[async_trait]
impl PermissionDecider for DenyAll {
    async fn decide(&self, _request: &PermissionRequest) -> PermissionDecision {
        PermissionDecision::Deny
    }
}

#[async_trait]
pub trait AgentAdapter: Send + Sync {
    /// 适配器 id，例如 `dsh`。
    fn id(&self) -> &'static str;

    /// 检查后端是否可用。
    async fn detect(&self) -> BackendStatus;

    /// 启动一次执行。
    async fn start(&self, req: WorkerRequest) -> Result<WorkerHandle>;
}

/// 测试用的适配器：不启动任何进程，直接回显提示词。
pub struct StubAdapter;

#[async_trait]
impl AgentAdapter for StubAdapter {
    fn id(&self) -> &'static str {
        "stub"
    }

    async fn detect(&self) -> BackendStatus {
        BackendStatus {
            id: "stub".into(),
            available: true,
            version: Some(env!("CARGO_PKG_VERSION").into()),
            reason: None,
        }
    }

    async fn start(&self, req: WorkerRequest) -> Result<WorkerHandle> {
        let (tx, events) = mpsc::channel(64);
        let (done_tx, done) = oneshot::channel();
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        // 测试开关：让 stub 变慢、或在第一次尝试时失败，用来覆盖暂停、取消和自动重试。
        let delay_ms = std::env::var("SUJINN_STUB_DELAY_MS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        let fail_always = env_flag("SUJINN_STUB_FAIL");
        let fail_if_new = env_flag("SUJINN_STUB_FAIL_IF_NEW");
        let write_file = std::env::var("SUJINN_STUB_WRITE_FILE")
            .ok()
            .filter(|value| !value.trim().is_empty());
        let write_content = std::env::var("SUJINN_STUB_WRITE_CONTENT")
            .unwrap_or_else(|_| "written by the sujinn stub\n".to_string());
        let stub_tokens = std::env::var("SUJINN_STUB_TOKENS")
            .ok()
            .and_then(|value| value.parse::<u64>().ok());
        let echo_env = std::env::var("SUJINN_STUB_ECHO_ENV")
            .ok()
            .filter(|name| !name.trim().is_empty());
        let new_session = req.session_id.is_none();
        let session_id = req
            .session_id
            .clone()
            .unwrap_or_else(|| format!("stub-{}", uuid::Uuid::new_v4()));
        tokio::spawn(async move {
            if task_cancel.is_cancelled() {
                let _ = done_tx.send(WorkerResult {
                    session_id,
                    final_text: String::new(),
                    error: Some("cancelled".into()),
                });
                return;
            }
            if delay_ms > 0 {
                tokio::select! {
                    _ = task_cancel.cancelled() => {
                        let _ = done_tx.send(WorkerResult {
                            session_id,
                            final_text: String::new(),
                            error: Some("cancelled".into()),
                        });
                        return;
                    }
                    _ = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                }
            }
            let _ = tx
                .send(WorkerEvent::Session {
                    session_id: session_id.clone(),
                })
                .await;
            let mut text = format!("（stub）已执行子任务 {}：{}", req.subtask_id, req.prompt);
            if let Some(name) = &echo_env {
                let value = req
                    .env
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| "<unset>".to_string());
                text.push_str(&format!(" [env {name}={value}]"));
            }
            let _ = tx
                .send(WorkerEvent::Status {
                    phase: "turn_start".into(),
                })
                .await;
            if fail_always || (fail_if_new && new_session) {
                let _ = tx
                    .send(WorkerEvent::Final {
                        text: String::new(),
                    })
                    .await;
                let _ = done_tx.send(WorkerResult {
                    session_id,
                    final_text: String::new(),
                    error: Some("stub failure (test mode)".into()),
                });
                return;
            }
            if let Some(relative) = &write_file {
                let relative = std::path::Path::new(relative);
                if relative.is_absolute()
                    || relative
                        .components()
                        .any(|part| matches!(part, std::path::Component::ParentDir))
                {
                    let _ = done_tx.send(WorkerResult {
                        session_id,
                        final_text: String::new(),
                        error: Some("stub write path must stay inside the work directory".into()),
                    });
                    return;
                }
                let destination = req.cwd.join(relative);
                let written = (|| -> std::io::Result<()> {
                    if let Some(parent) = destination.parent() {
                        std::fs::create_dir_all(parent)?;
                    }
                    std::fs::write(&destination, &write_content)
                })();
                if let Err(error) = written {
                    let _ = done_tx.send(WorkerResult {
                        session_id,
                        final_text: String::new(),
                        error: Some(format!("stub cannot write file: {error}")),
                    });
                    return;
                }
            }
            if let Some(tokens) = stub_tokens {
                let _ = tx.send(WorkerEvent::Usage { tokens }).await;
            }
            let _ = tx.send(WorkerEvent::Text { text: text.clone() }).await;
            let _ = tx.send(WorkerEvent::Final { text: text.clone() }).await;
            let _ = done_tx.send(WorkerResult {
                session_id,
                final_text: text,
                error: None,
            });
        });
        Ok(WorkerHandle {
            events,
            cancel,
            done,
        })
    }
}

fn env_flag(name: &str) -> bool {
    matches!(
        std::env::var(name).ok().as_deref(),
        Some("1") | Some("true") | Some("TRUE")
    )
}

/// 适配器注册表：按 id 找适配器。
pub struct Adapters {
    items: Vec<Arc<dyn AgentAdapter>>,
}

impl Adapters {
    pub fn new(items: Vec<Arc<dyn AgentAdapter>>) -> Self {
        Self { items }
    }

    pub fn get(&self, id: &str) -> Option<Arc<dyn AgentAdapter>> {
        self.items.iter().find(|a| a.id() == id).cloned()
    }

    pub fn all(&self) -> &[Arc<dyn AgentAdapter>] {
        &self.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> WorkerRequest {
        WorkerRequest {
            bot_id: "b1".into(),
            subtask_id: "s1".into(),
            cwd: std::env::temp_dir(),
            prompt: "写一个登录接口".into(),
            system_prompt: "你是后端工程师".into(),
            session_id: None,
            permission: Permission::Write,
            model: None,
            reasoning_effort: None,
            mcp_servers: vec![],
            env: Default::default(),
        }
    }

    #[tokio::test]
    async fn stub_echoes_the_prompt_and_reports_done() {
        let mut handle = StubAdapter.start(request()).await.unwrap();
        let result = handle.done.await.unwrap();
        assert!(result.error.is_none());
        assert!(result.final_text.contains("写一个登录接口"));
        assert!(result.session_id.starts_with("stub-"));

        let mut kinds = Vec::new();
        while let Ok(event) = handle.events.try_recv() {
            kinds.push(match event {
                WorkerEvent::Session { .. } => "session",
                WorkerEvent::Status { .. } => "status",
                WorkerEvent::Text { .. } => "text",
                WorkerEvent::Final { .. } => "final",
                _ => "other",
            });
        }
        assert_eq!(kinds, vec!["session", "status", "text", "final"]);
    }

    #[tokio::test]
    async fn stub_reuses_the_given_session_id() {
        let mut req = request();
        req.session_id = Some("stub-fixed".into());
        let handle = StubAdapter.start(req).await.unwrap();
        assert_eq!(handle.done.await.unwrap().session_id, "stub-fixed");
    }

    #[tokio::test]
    async fn detect_reports_available() {
        let status = StubAdapter.detect().await;
        assert_eq!(status.id, "stub");
        assert!(status.available);
    }

    #[test]
    fn adapters_registry_finds_by_id() {
        let adapters = Adapters::new(vec![Arc::new(StubAdapter)]);
        assert!(adapters.get("stub").is_some());
        assert!(adapters.get("dsh").is_none());
    }

    #[test]
    fn permission_sandbox_names() {
        assert_eq!(Permission::ReadOnly.sandbox_mode(), "read-only");
        assert_eq!(Permission::Write.sandbox_mode(), "workspace-write");
    }
}
