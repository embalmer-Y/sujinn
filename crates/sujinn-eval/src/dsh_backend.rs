//! DSH 执行器 + 独立验收 + 开发网关用量归集。
//!
//! 模型调用由 DSH（ACP）完成，模型路由必须由调用方通过
//! `DshAdapter::with_provider` 指向开发网关。每次 run 使用唯一的
//! `SUJINN_TASK_TOKEN`，执行后从网关 `/v1/usage` 读取该 token 的汇总用量，
//! 再通过 `AcceptanceVerifier`（独立于模型自报）决定 success。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde::Deserialize;
use sujinn_adapters::{
    AgentAdapter, DshAdapter, McpServerConfig, Permission, WorkerHandle, WorkerRequest,
};
use sujinn_core::cost::{PriceTable, TaskOutcomeKind, TokenUsage};
use uuid::Uuid;

use crate::{EvalBackend, EvalTask, RunOutput, RunRequest};

pub const TASK_TOKEN_ENV: &str = "SUJINN_TASK_TOKEN";
const EVAL_SYSTEM_PROMPT: &str = "You are a sujinn eval worker. Complete the user's task. When finished, reply with the final answer. Do not ask follow-up questions.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    pub accepted: bool,
    /// 必须由独立验收器给出，例如 `acceptance_script_passed`。
    pub success_basis: String,
    pub failure_class: Option<String>,
}

#[async_trait]
pub trait AcceptanceVerifier: Send + Sync {
    async fn verify(
        &self,
        task: &EvalTask,
        workspace: &Path,
        final_text: &str,
    ) -> Result<Verification>;
}

#[derive(Debug, Clone)]
pub struct PriceConfig {
    pub provider: String,
    pub model: String,
    pub table: PriceTable,
}

/// 用 Python 脚本做独立验收。脚本从 stdin 读 JSON：
/// `{task_id, family, workspace, final_text, params}`，向 stdout 写
/// `{accepted, success_basis, failure_class?, checks?}`。
pub struct ScriptAcceptance {
    script_root: PathBuf,
    python: PathBuf,
}

impl ScriptAcceptance {
    pub fn new(script_root: impl Into<PathBuf>) -> Self {
        let python = std::env::var_os("SUJINN_PYTHON")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("python3"));
        Self {
            script_root: script_root.into(),
            python,
        }
    }

    pub fn with_python(mut self, python: impl Into<PathBuf>) -> Self {
        self.python = python.into();
        self
    }
}

#[derive(Debug, Deserialize)]
struct ScriptResult {
    accepted: bool,
    success_basis: String,
    #[serde(default)]
    failure_class: Option<String>,
}

#[async_trait]
impl AcceptanceVerifier for ScriptAcceptance {
    async fn verify(
        &self,
        task: &EvalTask,
        workspace: &Path,
        final_text: &str,
    ) -> Result<Verification> {
        let script_name = task
            .acceptance_script
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("task {} has no acceptance_script", task.id))?;
        let script = self.script_root.join(script_name);
        if !script.is_file() {
            bail!("acceptance script not found: {}", script.display());
        }
        let input = serde_json::json!({
            "task_id": task.id,
            "family": task.family,
            "workspace": workspace,
            "final_text": final_text,
            "params": task.acceptance_params,
        });
        let mut child = Command::new(&self.python)
            .arg(&script)
            .current_dir(workspace)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| format!("start acceptance script {}", script.display()))?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            stdin.write_all(input.to_string().as_bytes())?;
        }
        let output = child.wait_with_output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        let parsed: ScriptResult = serde_json::from_str(stdout.trim()).with_context(|| {
            format!(
                "acceptance script {} returned invalid JSON; stderr: {}",
                script.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            )
        })?;
        if parsed.success_basis.trim().is_empty() {
            bail!("acceptance script returned an empty success_basis");
        }
        Ok(Verification {
            accepted: parsed.accepted,
            success_basis: parsed.success_basis,
            failure_class: parsed.failure_class,
        })
    }
}

#[derive(Debug, Deserialize)]
struct GatewayUsage {
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    reasoning_tokens: u64,
}

pub struct DshEvalBackend {
    adapter: DshAdapter,
    work_root: PathBuf,
    gateway_root_url: Option<String>,
    price: Option<PriceConfig>,
    verifier: Arc<dyn AcceptanceVerifier>,
    tools_mcp: Option<PathBuf>,
    python_tools: Option<PathBuf>,
    fixture_root: Option<PathBuf>,
    timeout: Duration,
    http: reqwest::Client,
}

impl DshEvalBackend {
    pub fn new(
        adapter: DshAdapter,
        work_root: impl Into<PathBuf>,
        verifier: Arc<dyn AcceptanceVerifier>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            adapter: adapter.with_fixed_tools(),
            work_root: work_root.into(),
            gateway_root_url: None,
            price: None,
            verifier,
            tools_mcp: None,
            python_tools: None,
            fixture_root: None,
            timeout: Duration::from_secs(600),
            http,
        }
    }

    /// 网关根地址，例如 `http://127.0.0.1:8787`；DSH 的 provider base URL
    /// 应由调用方设为 `<root>/v1`。
    pub fn with_gateway(mut self, root_url: impl Into<String>) -> Self {
        self.gateway_root_url = Some(root_url.into());
        self
    }

    pub fn with_price(mut self, price: PriceConfig) -> Self {
        self.price = Some(price);
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// 给 Worker 暴露固定工具 MCP。`command` 是 `sujinn-tools-mcp` 可执行文件。
    pub fn with_tool_mcp(
        mut self,
        command: impl Into<PathBuf>,
        python_tools: Option<PathBuf>,
    ) -> Self {
        self.tools_mcp = Some(command.into());
        self.python_tools = python_tools;
        self
    }

    /// 夹具根目录；task.fixture_dir 下的文件会复制到每次 run 的 workspace。
    pub fn with_fixture_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.fixture_root = Some(root.into());
        self
    }

    async fn fetch_usage(&self, token: &str) -> Result<GatewayUsage> {
        let Some(root) = &self.gateway_root_url else {
            return Ok(GatewayUsage {
                prompt_tokens: 0,
                completion_tokens: 0,
                cache_read_tokens: 0,
                reasoning_tokens: 0,
            });
        };
        let url = format!("{}/v1/usage", root.trim_end_matches('/'));
        let response = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .with_context(|| format!("query gateway usage at {url}"))?;
        if !response.status().is_success() {
            bail!("gateway usage query failed: {}", response.status());
        }
        response
            .json::<GatewayUsage>()
            .await
            .context("parse gateway usage response")
    }

    fn workspace_name(run_id: &str) -> String {
        let safe: String = run_id
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        let safe = if safe.is_empty() {
            "run".to_string()
        } else {
            safe
        };
        format!("{safe}-{}", Uuid::new_v4().simple())
    }
}

#[async_trait]
impl EvalBackend for DshEvalBackend {
    async fn run(&self, request: RunRequest) -> Result<RunOutput> {
        let started = Instant::now();
        let workspace = self.work_root.join(Self::workspace_name(&request.run_id));
        std::fs::create_dir_all(&workspace)
            .with_context(|| format!("create eval workspace {}", workspace.display()))?;
        if let (Some(fixture_dir), Some(fixture_root)) =
            (&request.task.fixture_dir, &self.fixture_root)
        {
            copy_fixture_dir(&fixture_root.join(fixture_dir), &workspace).with_context(|| {
                format!(
                    "copy fixtures for task {} from {}",
                    request.task.id,
                    fixture_root.join(fixture_dir).display()
                )
            })?;
        }
        let token = format!("eval-{}", Uuid::new_v4().simple());
        let mcp_servers = match &self.tools_mcp {
            Some(command) => {
                let command = fs::canonicalize(command).with_context(|| {
                    format!("resolve tools MCP executable {}", command.display())
                })?;
                let mut args = vec!["--root".to_string(), workspace.display().to_string()];
                if let Some(script) = &self.python_tools {
                    let script = fs::canonicalize(script).with_context(|| {
                        format!("resolve Python tools script {}", script.display())
                    })?;
                    args.push("--python-tools".into());
                    args.push(script.display().to_string());
                }
                vec![McpServerConfig::Stdio {
                    name: "sujinn-tools".into(),
                    command: command.display().to_string(),
                    args,
                    env: BTreeMap::new(),
                }]
            }
            None => vec![],
        };
        let worker = WorkerRequest {
            bot_id: "eval".into(),
            subtask_id: request.run_id.clone(),
            cwd: workspace.clone(),
            prompt: request.task.prompt.clone(),
            system_prompt: EVAL_SYSTEM_PROMPT.into(),
            session_id: None,
            permission: Permission::Write,
            model: None,
            reasoning_effort: None,
            mcp_servers,
            env: BTreeMap::from([(TASK_TOKEN_ENV.to_string(), token.clone())]),
        };
        let handle = self
            .adapter
            .start(worker)
            .await
            .context("start DSH eval worker")?;
        let WorkerHandle {
            mut events,
            cancel,
            done,
        } = handle;
        let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
        let (final_text, execution_error) = match tokio::time::timeout(self.timeout, done).await {
            Ok(Ok(result)) => (result.final_text, result.error),
            Ok(Err(error)) => (
                String::new(),
                Some(format!("DSH result channel closed: {error}")),
            ),
            Err(_) => {
                cancel.cancel();
                (String::new(), Some("DSH run timed out".to_string()))
            }
        };
        cancel.cancel();
        drain.abort();

        let gateway_usage = self.fetch_usage(&token).await?;
        let tokens = token_usage_from_gateway(&gateway_usage);
        let cost_micros = match &self.price {
            Some(price) => {
                price
                    .table
                    .cost(&price.provider, &price.model, tokens)?
                    .amount_micros
            }
            None => 0,
        };
        let (outcome, success_basis, failure_class) = if let Some(error) = execution_error {
            (
                TaskOutcomeKind::Failed,
                Some("dsh_session_failed".to_string()),
                Some(format!("dsh_error: {error}")),
            )
        } else {
            match self
                .verifier
                .verify(&request.task, &workspace, &final_text)
                .await
            {
                Ok(verification) if verification.accepted => (
                    TaskOutcomeKind::Accepted,
                    Some(verification.success_basis),
                    verification.failure_class,
                ),
                Ok(verification) => (
                    TaskOutcomeKind::Failed,
                    Some(verification.success_basis),
                    verification.failure_class,
                ),
                Err(error) => (
                    TaskOutcomeKind::Failed,
                    Some("verifier_error".to_string()),
                    Some(format!("verifier_error: {error}")),
                ),
            }
        };
        let budget_exhausted = cost_micros > request.task.budget_micros;
        Ok(RunOutput {
            outcome,
            success_basis,
            cost_micros,
            tokens,
            wall_ms: started.elapsed().as_millis() as u64,
            human_min: 0.0,
            budget_exhausted,
            failure_class,
        })
    }
}

fn token_usage_from_gateway(usage: &GatewayUsage) -> TokenUsage {
    let cache_read = usage.cache_read_tokens;
    let input_uncached = usage.prompt_tokens.saturating_sub(cache_read);
    let reasoning = usage.reasoning_tokens;
    let output_text = usage.completion_tokens.saturating_sub(reasoning);
    TokenUsage::new(input_uncached, cache_read, 0, output_text, reasoning)
}

fn copy_fixture_dir(source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)
        .with_context(|| format!("fixture directory not found: {}", source.display()))?;
    if !metadata.is_dir() {
        bail!("fixture path is not a directory: {}", source.display());
    }
    copy_dir_contents(source, destination)
}

fn copy_dir_contents(source: &Path, destination: &Path) -> Result<()> {
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let from = entry.path();
        let to = destination.join(entry.file_name());
        if file_type.is_symlink() {
            bail!("fixture contains a symlink: {}", from.display());
        }
        if file_type.is_dir() {
            fs::create_dir_all(&to)?;
            copy_dir_contents(&from, &to)?;
        } else if file_type.is_file() {
            fs::copy(&from, &to)
                .with_context(|| format!("copy fixture {} -> {}", from.display(), to.display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use sujinn_adapters::DshProviderConfig;
    use sujinn_core::cost::ModelPrice;

    #[test]
    fn converts_gateway_usage_to_exclusive_buckets() {
        let usage = GatewayUsage {
            prompt_tokens: 100,
            completion_tokens: 40,
            cache_read_tokens: 30,
            reasoning_tokens: 5,
        };
        let tokens = token_usage_from_gateway(&usage);
        assert_eq!(tokens.input_uncached, 70);
        assert_eq!(tokens.cache_read, 30);
        assert_eq!(tokens.cache_write, 0);
        assert_eq!(tokens.output_text, 35);
        assert_eq!(tokens.reasoning, 5);
        assert_eq!(tokens.total, 140);
    }

    fn price_table() -> PriceTable {
        PriceTable {
            id: "test".into(),
            currency: "CNY".into(),
            effective_from: "2026-12-28".into(),
            models: vec![ModelPrice {
                provider: "sujinn-gateway".into(),
                model: "sujinn-dev".into(),
                model_version: None,
                input_uncached_micros_per_million_tokens: 1_000_000,
                cache_read_micros_per_million_tokens: 100_000,
                cache_write_micros_per_million_tokens: 0,
                output_micros_per_million_tokens: 2_000_000,
                reasoning_micros_per_million_tokens: 2_000_000,
                time_of_day: None,
                service_tier: None,
                notes: None,
            }],
        }
    }

    struct ContainsVerifier(&'static str);

    #[async_trait]
    impl AcceptanceVerifier for ContainsVerifier {
        async fn verify(
            &self,
            _task: &EvalTask,
            _workspace: &Path,
            final_text: &str,
        ) -> Result<Verification> {
            let accepted = final_text.contains(self.0);
            Ok(Verification {
                accepted,
                success_basis: "test_contains".into(),
                failure_class: (!accepted).then(|| "text_mismatch".into()),
            })
        }
    }

    #[tokio::test]
    #[ignore = "requires local dsh binary; run manually with --ignored"]
    async fn dsh_backend_reads_gateway_usage_and_runs_verifier() {
        use sujinn_adapters::DshAdapter;
        use sujinn_gateway::{GatewayConfig, GatewayState, UsageLedger, router};
        use tokio::net::TcpListener;

        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                model: "sujinn-dev".into(),
                mock_reply: "sujinn gateway mock answer".into(),
                ..GatewayConfig::default()
            },
            ledger.clone(),
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let gateway = tokio::spawn(async move {
            axum::serve(listener, router(state)).await.unwrap();
        });
        let base_url = format!("http://{address}");
        let adapter = DshAdapter::new(dir.path().join("acp"), Arc::new(sujinn_adapters::AllowAll))
            .with_provider(DshProviderConfig {
                provider: "sujinn-gateway".into(),
                base_url: format!("{base_url}/v1"),
                model: "sujinn-dev".into(),
                api_key_env: TASK_TOKEN_ENV.into(),
                display_name: None,
            });
        let backend = DshEvalBackend::new(
            adapter,
            dir.path().join("runs"),
            Arc::new(ContainsVerifier("sujinn gateway mock answer")),
        )
        .with_gateway(base_url)
        .with_price(PriceConfig {
            provider: "sujinn-gateway".into(),
            model: "sujinn-dev".into(),
            table: price_table(),
        })
        .with_timeout(Duration::from_secs(30));
        let request = RunRequest {
            run_id: "test-run".into(),
            task: EvalTask {
                id: "task".into(),
                family: "eval".into(),
                title: "eval".into(),
                prompt: "Reply with the final answer only. Do not call tools.".into(),
                input_files: vec![],
                acceptance: "contains mock answer".into(),
                fixture_dir: None,
                acceptance_script: None,
                acceptance_params: serde_json::Value::Null,
                budget_micros: 10_000_000,
                kind: crate::TaskKind::Main,
            },
            arm: crate::Arm::NoMemory,
            repeat_index: 0,
        };
        let output = backend.run(request).await.unwrap();
        assert_eq!(output.outcome, TaskOutcomeKind::Accepted);
        assert!(output.cost_micros > 0);
        assert!(output.tokens.total > 0);
        assert!(output.success_basis.as_deref() == Some("test_contains"));
        assert!(output.failure_class.is_none());
        gateway.abort();
    }

    struct FileVerifier;

    #[async_trait]
    impl AcceptanceVerifier for FileVerifier {
        async fn verify(
            &self,
            _task: &EvalTask,
            workspace: &Path,
            _final_text: &str,
        ) -> Result<Verification> {
            let content = std::fs::read_to_string(workspace.join("hello.txt")).ok();
            let accepted = content.as_deref() == Some("hello from fixed mcp");
            Ok(Verification {
                accepted,
                success_basis: "test_file_exists".into(),
                failure_class: (!accepted).then(|| "file_missing".into()),
            })
        }
    }

    #[tokio::test]
    #[ignore = "requires local dsh and sujinn-tools-mcp; run manually with --ignored"]
    async fn dsh_calls_fixed_mcp_tool() {
        use sujinn_adapters::DshAdapter;
        use sujinn_gateway::{GatewayConfig, GatewayState, MockToolCall, UsageLedger, router};
        use tokio::net::TcpListener;

        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                model: "sujinn-dev".into(),
                mock_reply: "tool completed".into(),
                mock_tool_call: Some(MockToolCall {
                    name: "mcp__sujinn-tools__file_write".into(),
                    arguments: serde_json::json!({
                        "path": "hello.txt",
                        "content": "hello from fixed mcp"
                    }),
                }),
                ..GatewayConfig::default()
            },
            ledger,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let gateway = tokio::spawn(async move {
            axum::serve(listener, router(state)).await.unwrap();
        });
        let base_url = format!("http://{address}");

        let mcp_bin = std::env::var_os("SUJINN_TOOLS_MCP_BIN")
            .map(PathBuf::from)
            .or_else(|| {
                let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../target/debug/sujinn-tools-mcp");
                path.is_file().then_some(path)
            })
            .expect("set SUJINN_TOOLS_MCP_BIN or build sujinn-tools-mcp");
        let adapter = DshAdapter::new(dir.path().join("acp"), Arc::new(sujinn_adapters::AllowAll))
            .with_provider(DshProviderConfig {
                provider: "sujinn-gateway".into(),
                base_url: format!("{base_url}/v1"),
                model: "sujinn-dev".into(),
                api_key_env: TASK_TOKEN_ENV.into(),
                display_name: None,
            });
        let backend = DshEvalBackend::new(adapter, dir.path().join("runs"), Arc::new(FileVerifier))
            .with_gateway(base_url)
            .with_tool_mcp(mcp_bin, None)
            .with_timeout(Duration::from_secs(30));
        let request = RunRequest {
            run_id: "fixed-mcp-run".into(),
            task: EvalTask {
                id: "fixed-mcp".into(),
                family: "eval".into(),
                title: "fixed mcp".into(),
                prompt: "Create hello.txt using the fixed file_write tool.".into(),
                input_files: vec![],
                acceptance: "hello.txt exists".into(),
                fixture_dir: None,
                acceptance_script: None,
                acceptance_params: serde_json::Value::Null,
                budget_micros: 10_000_000,
                kind: crate::TaskKind::Main,
            },
            arm: crate::Arm::NoMemory,
            repeat_index: 0,
        };
        let output = backend.run(request).await.unwrap();
        assert_eq!(
            output.outcome,
            TaskOutcomeKind::Accepted,
            "failure: {:?}",
            output.failure_class
        );
        gateway.abort();
    }

    #[tokio::test]
    #[ignore = "requires local dsh, sujinn-tools-mcp and Python document deps; run manually"]
    async fn dsh_runs_r0_task_end_to_end() {
        use sujinn_adapters::DshAdapter;
        use sujinn_gateway::{GatewayConfig, GatewayState, MockToolCall, UsageLedger, router};
        use tokio::net::TcpListener;

        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let suite =
            crate::EvalSuite::from_path(manifest_dir.join("../../eval/suites/r0-main.json"))
                .unwrap();
        let task = suite
            .tasks
            .into_iter()
            .find(|task| task.id == "fc01-merge-pdfs")
            .expect("fc01 task");
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                model: "sujinn-dev".into(),
                mock_reply: "merged".into(),
                mock_tool_call: Some(MockToolCall {
                    name: "mcp__sujinn-tools__pdf_merge".into(),
                    arguments: serde_json::json!({
                        "inputs": ["alpha.pdf", "beta.pdf", "gamma.pdf"],
                        "output": "merged.pdf"
                    }),
                }),
                ..GatewayConfig::default()
            },
            ledger,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let gateway = tokio::spawn(async move {
            axum::serve(listener, router(state)).await.unwrap();
        });
        let base_url = format!("http://{address}");
        let mcp_bin = std::env::var_os("SUJINN_TOOLS_MCP_BIN")
            .map(PathBuf::from)
            .or_else(|| {
                let path = manifest_dir.join("../../target/debug/sujinn-tools-mcp");
                path.is_file().then_some(path)
            })
            .expect("set SUJINN_TOOLS_MCP_BIN or build sujinn-tools-mcp");
        let python_script = manifest_dir.join("../../runtime/python/doc_tools.py");
        let adapter = DshAdapter::new(dir.path().join("acp"), Arc::new(sujinn_adapters::AllowAll))
            .with_provider(DshProviderConfig {
                provider: "sujinn-gateway".into(),
                base_url: format!("{base_url}/v1"),
                model: "sujinn-dev".into(),
                api_key_env: TASK_TOKEN_ENV.into(),
                display_name: None,
            });
        let backend = DshEvalBackend::new(
            adapter,
            dir.path().join("runs"),
            Arc::new(ScriptAcceptance::new(
                manifest_dir.join("../../eval/acceptance"),
            )),
        )
        .with_gateway(base_url)
        .with_fixture_root(manifest_dir.join("../../eval/fixtures"))
        .with_tool_mcp(mcp_bin, Some(python_script))
        .with_timeout(Duration::from_secs(60));
        let output = backend
            .run(RunRequest {
                run_id: "fc01-e2e".into(),
                task,
                arm: crate::Arm::NoMemory,
                repeat_index: 0,
            })
            .await
            .unwrap();
        assert_eq!(
            output.outcome,
            TaskOutcomeKind::Accepted,
            "failure: {:?}",
            output.failure_class
        );
        gateway.abort();
    }

    #[test]
    fn fixture_directory_is_copied_recursively() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("fixture");
        std::fs::create_dir_all(source.join("nested")).unwrap();
        std::fs::write(source.join("a.txt"), "a").unwrap();
        std::fs::write(source.join("nested/b.txt"), "b").unwrap();
        let destination = dir.path().join("workspace");
        copy_fixture_dir(&source, &destination).unwrap();
        assert_eq!(
            std::fs::read_to_string(destination.join("a.txt")).unwrap(),
            "a"
        );
        assert_eq!(
            std::fs::read_to_string(destination.join("nested/b.txt")).unwrap(),
            "b"
        );
    }

    #[tokio::test]
    async fn script_acceptance_returns_json_verdict() {
        let dir = tempfile::tempdir().unwrap();
        let script_root = dir.path().join("scripts");
        std::fs::create_dir_all(&script_root).unwrap();
        std::fs::write(
            script_root.join("check.py"),
            r#"import json, sys
data = json.load(sys.stdin)
accepted = data["params"]["need"] in data["final_text"]
print(json.dumps({"accepted": accepted, "success_basis": "test", "failure_class": None if accepted else "missing"}))
"#,
        )
        .unwrap();
        let workspace = dir.path().join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let task = EvalTask {
            id: "script-test".into(),
            family: "eval".into(),
            title: "script".into(),
            prompt: "p".into(),
            input_files: vec![],
            acceptance: "a".into(),
            fixture_dir: None,
            acceptance_script: Some("check.py".into()),
            acceptance_params: serde_json::json!({"need": "yes"}),
            budget_micros: 100,
            kind: crate::TaskKind::Main,
        };
        let verifier = ScriptAcceptance::new(&script_root);
        let ok = verifier.verify(&task, &workspace, "yes").await.unwrap();
        assert!(ok.accepted);
        let no = verifier.verify(&task, &workspace, "no").await.unwrap();
        assert!(!no.accepted);
        assert_eq!(no.failure_class.as_deref(), Some("missing"));
    }
}
