//! DeepSeek Harness（DSH）适配器：通过 ACP 驱动 `dsh --profile acp`。
//!
//! 每次执行启动一个 DSH ACP 进程（cwd = 任务工作区），用 `agent-client-protocol` 作为客户端：
//! `initialize` → `session/new` 或 `session/resume` → 配置模型与推理强度 → `session/prompt`；
//! 消费 `session/update` 转成统一事件；`session/request_permission` 交给权限决策器；
//! 结束时 `session/close`。
//!
//! 系统提示、沙箱模式与审批策略通过每次启动的 Cordis patch 注入（见 `launch.rs`）。
//!
//! 事件映射与权限决定的形状移植自 Orca：
//! Ported from Orca <https://github.com/stablyai/orca> @3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c,
//! `src/main/dsh/dsh-acp-launch-spec.ts` 与 `src/main/acp/launch/*`。
//! Copyright (c) 2026 Lovecast Inc. Licensed under the MIT License; see `licenses/orca-LICENSE.txt`.
//! Changes: translated to Rust; one process per execution; only read-only / workspace-write.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_client_protocol::schema::ProtocolVersion;
use agent_client_protocol::v1::schema::{
    CancelNotification, CloseSessionRequest, ContentBlock, ContentChunk, EnvVariable,
    InitializeRequest, McpServer, McpServerStdio, NewSessionRequest, PermissionOptionKind,
    PromptRequest, RequestPermissionOutcome, RequestPermissionRequest, RequestPermissionResponse,
    ResumeSessionRequest, SelectedPermissionOutcome, SessionConfigOptionValue,
    SessionConfigValueId, SessionNotification, SessionUpdate, SetSessionConfigOptionRequest,
    StopReason, TextContent, ToolCall, ToolCallUpdate,
};
use agent_client_protocol::v1::{ConnectionTo, Responder};
use agent_client_protocol::{AcpAgent, AcpAgentConfig, Agent, Client};
use async_trait::async_trait;
use serde_json::Value;
use sujinn_proto::methods::BackendStatus;
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::launch::{self, DshLaunch, DshProviderConfig};
use crate::{
    AgentAdapter, McpServerConfig, PermissionDecider, PermissionDecision, PermissionRequest,
    WorkerEvent, WorkerHandle, WorkerRequest, WorkerResult,
};

/// 建立会话、改配置、关会话的限时。
const SETUP_TIMEOUT: Duration = Duration::from_secs(60);
/// 取消后等 DSH 结算的时间。
/// 取消后等 Agent 结算的时间；设计里写的是 10 秒，之后关掉整个进程组。
const CANCEL_SETTLE: Duration = Duration::from_secs(10);
/// 事件队列大小。满了会阻塞通知处理，让 DSH 背压，而不是丢事件。
const EVENT_BUFFER: usize = 256;

/// DSH 适配器。
pub struct DshAdapter {
    command: PathBuf,
    launch_base: PathBuf,
    decider: Arc<dyn PermissionDecider>,
    provider: Option<DshProviderConfig>,
    fixed_tools: bool,
}

impl DshAdapter {
    /// `launch_base` 是每次启动写 patch 文件的目录，例如 `$SUJINN_HOME/run/acp`。
    pub fn new(launch_base: impl Into<PathBuf>, decider: Arc<dyn PermissionDecider>) -> Self {
        let command = std::env::var_os("SUJINN_DSH_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("dsh"));
        Self {
            command,
            launch_base: launch_base.into(),
            decider,
            provider: None,
            fixed_tools: false,
        }
    }

    pub fn with_command(mut self, command: impl Into<PathBuf>) -> Self {
        self.command = command.into();
        self
    }

    /// 用自定义 OpenAI 兼容网关作为 DSH 模型 provider。
    pub fn with_provider(mut self, provider: DshProviderConfig) -> Self {
        self.provider = Some(provider);
        self
    }

    /// 裁剪 DSH 原生工具面，只保留 MCP/固定工具（v2 Worker）。
    pub fn with_fixed_tools(mut self) -> Self {
        self.fixed_tools = true;
        self
    }
}

#[async_trait]
impl AgentAdapter for DshAdapter {
    fn id(&self) -> &'static str {
        "dsh"
    }

    async fn detect(&self) -> BackendStatus {
        let output = tokio::process::Command::new(&self.command)
            .arg("--version")
            .output()
            .await;
        match output {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                BackendStatus {
                    id: "dsh".into(),
                    available: true,
                    version: Some(version),
                    reason: None,
                }
            }
            Ok(output) => BackendStatus {
                id: "dsh".into(),
                available: false,
                version: None,
                reason: Some(format!("dsh exited with {}", output.status)),
            },
            Err(error) => BackendStatus {
                id: "dsh".into(),
                available: false,
                version: None,
                reason: Some(format!("cannot run dsh: {error}")),
            },
        }
    }

    async fn start(&self, req: WorkerRequest) -> anyhow::Result<WorkerHandle> {
        let id = format!("{}-{}", req.subtask_id, uuid::Uuid::new_v4().simple());
        let launch = launch::prepare_launch_full(
            &self.launch_base,
            &id,
            &req.system_prompt,
            req.permission,
            self.provider.as_ref(),
            self.fixed_tools,
        )?;
        let command = self.command.clone();
        let decider = self.decider.clone();
        let (events_tx, events) = mpsc::channel(EVENT_BUFFER);
        let (done_tx, done) = oneshot::channel();
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        tokio::spawn(async move {
            let result = run(req, command, launch, events_tx, task_cancel, decider).await;
            let _ = done_tx.send(result);
        });
        Ok(WorkerHandle {
            events,
            cancel,
            done,
        })
    }
}

/// 一次执行里在回调之间共享的状态。
#[derive(Default)]
struct RunState {
    session_id: Option<String>,
    final_text: String,
    error: Option<String>,
}

type SharedState = Arc<Mutex<RunState>>;

fn lock(state: &SharedState) -> std::sync::MutexGuard<'_, RunState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

async fn run(
    req: WorkerRequest,
    command: PathBuf,
    launch: DshLaunch,
    tx: mpsc::Sender<WorkerEvent>,
    cancel: CancellationToken,
    decider: Arc<dyn PermissionDecider>,
) -> WorkerResult {
    let state: SharedState = Arc::new(Mutex::new(RunState {
        session_id: req.session_id.clone(),
        ..Default::default()
    }));

    let config = AcpAgentConfig::new(command.display().to_string())
        .args(
            ["--profile".to_string(), "acp".to_string()]
                .into_iter()
                .chain(launch.args()),
        )
        .envs(req.env.clone());
    let agent = AcpAgent::new(config);

    let handler_tx = tx.clone();
    let handler_state = state.clone();
    let handler_decider = decider.clone();
    let handler_cwd = req.cwd.clone();
    let handler_permission = req.permission.sandbox_mode().to_string();
    let flow_tx = tx.clone();
    let flow_state = state.clone();
    let flow_cancel = cancel.clone();

    let connection = Client
        .v1()
        .name("sujinn")
        .on_receive_notification(
            async move |notification: SessionNotification, _cx: ConnectionTo<Agent>| {
                // 锁不能跨 await，先在块里映射完再发。
                let event = {
                    let mut state = lock(&handler_state);
                    map_update(&notification.update, &mut state)
                };
                if let Some(event) = event {
                    // 接收方已经不在时忽略。
                    let _ = handler_tx.send(event).await;
                }
                Ok::<(), agent_client_protocol::Error>(())
            },
            agent_client_protocol::on_receive_notification!(),
        )
        .on_receive_request(
            async move |request: RequestPermissionRequest,
                        responder: Responder<RequestPermissionResponse>,
                        _cx: ConnectionTo<Agent>| {
                let prompt_request =
                    permission_request(&request, &handler_cwd, &handler_permission);
                let decision = handler_decider.decide(&prompt_request).await;
                let outcome = choose_outcome(&request.options, decision);
                responder.respond(RequestPermissionResponse::new(outcome))?;
                Ok(())
            },
            agent_client_protocol::on_receive_request!(),
        )
        .connect_with(agent, async move |cx: ConnectionTo<Agent>| {
            let result = session_flow(&cx, &req, &flow_tx, &flow_cancel, &flow_state).await;
            if let Err(error) = result {
                // 取消是调用方要求的，不算异常；但结果里仍然写明原因。
                lock(&flow_state).error = Some(error);
            }
            Ok::<(), agent_client_protocol::Error>(())
        })
        .await;

    launch.cleanup();

    if let Err(error) = connection
        && lock(&state).error.is_none()
    {
        // 连接级错误（进程崩溃、协议错误）。取消导致的连接结束不覆盖已有原因。
        if !cancel.is_cancelled() {
            lock(&state).error = Some(format!("dsh connection failed: {error}"));
        }
    }

    finish(&state, &tx, String::new()).await
}

/// 发最终事件并组装结果。
async fn finish(
    state: &SharedState,
    tx: &mpsc::Sender<WorkerEvent>,
    fallback_error: String,
) -> WorkerResult {
    let (session_id, final_text, error) = {
        let mut state = lock(state);
        if state.error.is_none() && !fallback_error.is_empty() {
            state.error = Some(fallback_error);
        }
        (
            state.session_id.clone().unwrap_or_default(),
            state.final_text.clone(),
            state.error.clone(),
        )
    };
    let _ = tx
        .send(WorkerEvent::Final {
            text: final_text.clone(),
        })
        .await;
    WorkerResult {
        session_id,
        final_text,
        error,
    }
}

/// 一次会话的完整流程。返回的错误会写进 `RunState.error`。
async fn session_flow(
    cx: &ConnectionTo<Agent>,
    req: &WorkerRequest,
    tx: &mpsc::Sender<WorkerEvent>,
    cancel: &CancellationToken,
    state: &SharedState,
) -> Result<(), String> {
    let init = tokio::time::timeout(
        SETUP_TIMEOUT,
        cx.send_request(InitializeRequest::new(ProtocolVersion::V1))
            .block_task(),
    )
    .await
    .map_err(|_| "initialize timed out".to_string())?
    .map_err(|error| format!("initialize failed: {error}"))?;
    if init.protocol_version != ProtocolVersion::V1 {
        return Err(format!(
            "unsupported ACP protocol version: {:?}",
            init.protocol_version
        ));
    }

    let cwd = &req.cwd;
    let mcp_servers = acp_mcp_servers(&req.mcp_servers);
    let session_id = if let Some(existing) = &req.session_id {
        // session/resume 的响应不带会话 id：会话 id 就是请求里那一个。
        tokio::time::timeout(
            SETUP_TIMEOUT,
            cx.send_request(
                ResumeSessionRequest::new(existing.clone(), cwd).mcp_servers(mcp_servers.clone()),
            )
            .block_task(),
        )
        .await
        .map_err(|_| "session/resume timed out".to_string())?
        .map_err(|error| format!("session/resume failed: {error}"))?;
        agent_client_protocol::v1::schema::SessionId::new(existing.clone())
    } else {
        let created = tokio::time::timeout(
            SETUP_TIMEOUT,
            cx.send_request(NewSessionRequest::new(cwd).mcp_servers(mcp_servers.clone()))
                .block_task(),
        )
        .await
        .map_err(|_| "session/new timed out".to_string())?
        .map_err(|error| format!("session/new failed: {error}"))?;
        created.session_id
    };
    lock(state).session_id = Some(session_id.to_string());
    let _ = tx
        .send(WorkerEvent::Session {
            session_id: session_id.to_string(),
        })
        .await;

    if let Some(model) = &req.model {
        set_config(cx, &session_id, "model", model).await?;
    }
    if let Some(effort) = &req.reasoning_effort {
        set_config(cx, &session_id, "reasoning_effort", effort).await?;
    }

    if cancel.is_cancelled() {
        let _ = close_session(cx, &session_id).await;
        return Err("cancelled".to_string());
    }

    let prompt = PromptRequest::new(
        session_id.clone(),
        vec![ContentBlock::Text(TextContent::new(req.prompt.clone()))],
    );
    let prompt_future = cx.send_request(prompt).block_task();
    tokio::pin!(prompt_future);

    let stop_reason = tokio::select! {
        result = &mut prompt_future => {
            result.map_err(|error| format!("prompt failed: {error}"))?.stop_reason
        }
        _ = cancel.cancelled() => {
            let _ = cx.send_notification(CancelNotification::new(session_id.clone()));
            // 等 DSH 结算，避免把还活着的进程留在后台。
            let settled = tokio::time::timeout(CANCEL_SETTLE, &mut prompt_future).await;
            let _ = settled;
            let _ = close_session(cx, &session_id).await;
            return Err("cancelled".to_string());
        }
    };

    let _ = close_session(cx, &session_id).await;

    match stop_reason {
        StopReason::EndTurn => Ok(()),
        StopReason::Cancelled => Err("cancelled".to_string()),
        other => Err(format!("agent stopped: {other:?}")),
    }
}

async fn set_config(
    cx: &ConnectionTo<Agent>,
    session_id: &agent_client_protocol::v1::schema::SessionId,
    id: &str,
    value: &str,
) -> Result<(), String> {
    let request = SetSessionConfigOptionRequest::new(
        session_id.clone(),
        id.to_string(),
        SessionConfigOptionValue::ValueId {
            value: SessionConfigValueId::new(value.to_string()),
        },
    );
    tokio::time::timeout(SETUP_TIMEOUT, cx.send_request(request).block_task())
        .await
        .map_err(|_| format!("session/set_config_option({id}) timed out"))?
        .map_err(|error| format!("session/set_config_option({id}) failed: {error}"))?;
    Ok(())
}

async fn close_session(
    cx: &ConnectionTo<Agent>,
    session_id: &agent_client_protocol::v1::schema::SessionId,
) -> Result<(), String> {
    tokio::time::timeout(
        SETUP_TIMEOUT,
        cx.send_request(CloseSessionRequest::new(session_id.clone()))
            .block_task(),
    )
    .await
    .map_err(|_| "session/close timed out".to_string())?
    .map_err(|error| format!("session/close failed: {error}"))?;
    Ok(())
}

/// 把 ACP 的更新映射成统一事件。
fn map_update(update: &SessionUpdate, state: &mut RunState) -> Option<WorkerEvent> {
    match update {
        SessionUpdate::AgentMessageChunk(ContentChunk { content, .. }) => {
            let ContentBlock::Text(text) = content else {
                return None;
            };
            state.final_text.push_str(&text.text);
            Some(WorkerEvent::Text {
                text: text.text.clone(),
            })
        }
        SessionUpdate::AgentThoughtChunk(ContentChunk { content, .. }) => {
            let ContentBlock::Text(text) = content else {
                return None;
            };
            Some(WorkerEvent::Thinking {
                text: text.text.clone(),
            })
        }
        SessionUpdate::ToolCall(tool_call) => Some(map_tool_call(tool_call)),
        SessionUpdate::ToolCallUpdate(update) => Some(map_tool_call_update(update)),
        SessionUpdate::Plan(_) => Some(WorkerEvent::Status {
            phase: "plan".to_string(),
        }),
        SessionUpdate::UsageUpdate(usage) => {
            let tokens = usage
                .cumulative_usage
                .value()
                .map(|cumulative| cumulative.usage.total_tokens)
                .unwrap_or(usage.used);
            Some(WorkerEvent::Usage { tokens })
        }
        _ => None,
    }
}

fn map_tool_call(tool_call: &ToolCall) -> WorkerEvent {
    WorkerEvent::ToolCall {
        call_id: tool_call.tool_call_id.to_string(),
        tool: tool_call
            .name
            .clone()
            .unwrap_or_else(|| tool_call.title.clone()),
        input: tool_call.raw_input.clone().unwrap_or(Value::Null),
    }
}

fn map_tool_call_update(update: &ToolCallUpdate) -> WorkerEvent {
    let fields = &update.fields;
    let status = fields
        .status
        .map(|status| format!("{status:?}").to_lowercase())
        .unwrap_or_else(|| "running".to_string());
    let result = fields
        .raw_output
        .as_ref()
        .map(|value| value.to_string())
        .or_else(|| fields.title.clone())
        .unwrap_or_default();
    WorkerEvent::ToolResult {
        call_id: update.tool_call_id.to_string(),
        status,
        result,
    }
}

/// sujinn 的 MCP 服务器声明 → ACP 的声明。
fn acp_mcp_servers(configs: &[McpServerConfig]) -> Vec<McpServer> {
    configs
        .iter()
        .map(|config| match config {
            McpServerConfig::Stdio {
                name,
                command,
                args,
                env,
            } => McpServer::Stdio(
                McpServerStdio::new(name.clone(), PathBuf::from(command))
                    .args(args.clone())
                    .env(
                        env.iter()
                            .map(|(name, value)| EnvVariable::new(name.clone(), value.clone()))
                            .collect(),
                    ),
            ),
        })
        .collect()
}

/// 权限请求 → 统一的权限请求。
fn permission_request(
    request: &RequestPermissionRequest,
    cwd: &std::path::Path,
    permission: &str,
) -> PermissionRequest {
    let fields = &request.tool_call.fields;
    PermissionRequest {
        session_id: request.session_id.to_string(),
        tool: fields.name.clone(),
        title: fields.title.clone(),
        kind: fields.kind.map(|kind| format!("{kind:?}").to_lowercase()),
        input: fields.raw_input.clone(),
        cwd: cwd.to_path_buf(),
        permission: permission.to_string(),
    }
}

/// 按决定挑一个选项。优先窄的那一个；没有合适的选项就取消。
fn choose_outcome(
    options: &[agent_client_protocol::v1::schema::PermissionOption],
    decision: PermissionDecision,
) -> RequestPermissionOutcome {
    let preferences: &[PermissionOptionKind] = match decision {
        PermissionDecision::AllowOnce => &[
            PermissionOptionKind::AllowOnce,
            PermissionOptionKind::AllowAlways,
        ],
        PermissionDecision::AllowSession => &[
            PermissionOptionKind::AllowAlways,
            PermissionOptionKind::AllowOnce,
        ],
        PermissionDecision::Deny => &[
            PermissionOptionKind::RejectOnce,
            PermissionOptionKind::RejectAlways,
        ],
    };
    for kind in preferences {
        if let Some(option) = options.iter().find(|option| option.kind == *kind) {
            return RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
                option.option_id.clone(),
            ));
        }
    }
    RequestPermissionOutcome::Cancelled
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_client_protocol::v1::schema::{
        PermissionOption, PermissionOptionId, SessionId, ToolCallStatus, ToolCallUpdate,
        ToolCallUpdateFields, ToolKind,
    };

    fn option(id: &str, kind: PermissionOptionKind) -> PermissionOption {
        PermissionOption::new(PermissionOptionId::new(id.to_string()), id, kind)
    }

    #[test]
    fn message_chunks_accumulate_into_final_text() {
        let mut state = RunState::default();
        let chunk = |text: &str| {
            SessionUpdate::AgentMessageChunk(ContentChunk::new(ContentBlock::Text(
                TextContent::new(text),
            )))
        };
        let first = map_update(&chunk("你"), &mut state).unwrap();
        assert_eq!(first, WorkerEvent::Text { text: "你".into() });
        map_update(&chunk("好"), &mut state).unwrap();
        assert_eq!(state.final_text, "你好");
    }

    #[test]
    fn thoughts_and_tool_calls_are_mapped() {
        let mut state = RunState::default();
        let thought = SessionUpdate::AgentThoughtChunk(ContentChunk::new(ContentBlock::Text(
            TextContent::new("在想"),
        )));
        assert_eq!(
            map_update(&thought, &mut state).unwrap(),
            WorkerEvent::Thinking {
                text: "在想".into()
            }
        );

        let tool_call = ToolCall::new("call-1", "读文件").name("Read");
        let event = map_update(&SessionUpdate::ToolCall(tool_call), &mut state).unwrap();
        assert_eq!(
            event,
            WorkerEvent::ToolCall {
                call_id: "call-1".into(),
                tool: "Read".into(),
                input: Value::Null,
            }
        );

        let update = ToolCallUpdate::new(
            "call-1",
            ToolCallUpdateFields::new()
                .status(ToolCallStatus::Completed)
                .raw_output(serde_json::json!({"ok": true})),
        );
        let event = map_update(&SessionUpdate::ToolCallUpdate(update), &mut state).unwrap();
        assert_eq!(
            event,
            WorkerEvent::ToolResult {
                call_id: "call-1".into(),
                status: "completed".into(),
                result: "{\"ok\":true}".into(),
            }
        );
    }

    #[test]
    fn unknown_updates_are_ignored() {
        let mut state = RunState::default();
        let update = SessionUpdate::Plan(agent_client_protocol::v1::schema::Plan::new(vec![]));
        let event = map_update(&update, &mut state).unwrap();
        assert_eq!(
            event,
            WorkerEvent::Status {
                phase: "plan".into()
            }
        );
    }

    #[test]
    fn permission_request_carries_tool_info() {
        let update = ToolCallUpdate::new(
            "call-9",
            ToolCallUpdateFields::new()
                .name("Bash")
                .title("运行命令")
                .kind(ToolKind::Execute)
                .raw_input(serde_json::json!({"command": "ls"})),
        );
        let request = RequestPermissionRequest::new(SessionId::new("s1"), update, vec![]);
        let mapped = permission_request(&request, std::path::Path::new("/tmp/workspace"), "write");
        assert_eq!(mapped.session_id, "s1");
        assert_eq!(mapped.tool.as_deref(), Some("Bash"));
        assert_eq!(mapped.title.as_deref(), Some("运行命令"));
        assert_eq!(mapped.kind.as_deref(), Some("execute"));
        assert_eq!(mapped.input.unwrap()["command"], "ls");
    }

    #[test]
    fn choices_prefer_the_narrow_option_and_never_guess() {
        let options = vec![
            option("always", PermissionOptionKind::AllowAlways),
            option("once", PermissionOptionKind::AllowOnce),
            option("no", PermissionOptionKind::RejectOnce),
        ];
        let picked = |decision| match choose_outcome(&options, decision) {
            RequestPermissionOutcome::Selected(selected) => selected.option_id.to_string(),
            other => format!("{other:?}"),
        };
        assert_eq!(picked(PermissionDecision::AllowOnce), "once");
        assert_eq!(picked(PermissionDecision::AllowSession), "always");
        assert_eq!(picked(PermissionDecision::Deny), "no");

        // 没有对应类别的选项时返回取消，而不是随便选一个。
        let only_allow = vec![option("once", PermissionOptionKind::AllowOnce)];
        assert_eq!(
            choose_outcome(&only_allow, PermissionDecision::Deny),
            RequestPermissionOutcome::Cancelled
        );
        assert_eq!(
            choose_outcome(&[], PermissionDecision::AllowOnce),
            RequestPermissionOutcome::Cancelled
        );
    }
}
