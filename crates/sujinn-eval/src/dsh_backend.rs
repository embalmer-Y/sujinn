//! DSH 执行器 + 独立验收 + 开发网关用量归集。
//!
//! 模型调用由 DSH（ACP）完成，模型路由必须由调用方通过
//! `DshAdapter::with_provider` 指向开发网关。每次 run 使用唯一的
//! `SUJINN_TASK_TOKEN`，执行后从网关 `/v1/usage` 读取汇总用量，并用
//! `/v1/usage/calls` 的逐调用时间戳按调用计费（旧网关回退到汇总用量），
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
use sujinn_core::cost::{CostComponents, PriceTable, TaskOutcomeKind, TokenUsage};
use uuid::Uuid;

use crate::{Arm, EvalBackend, EvalTask, ExperienceBank, InjectionMode, RunOutput, RunRequest};

pub const TASK_TOKEN_ENV: &str = "SUJINN_TASK_TOKEN";
const EVAL_SYSTEM_PROMPT: &str = "You are a sujinn eval worker. Complete the user's task. When finished, reply with the final answer. If the request is under-specified or the available tools cannot do something, say so clearly instead of guessing; ask for clarification only when the task truly requires it.";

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

#[derive(Debug, Clone, Deserialize)]
struct GatewayUsageCall {
    ts_ms: i64,
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
    #[serde(default)]
    cache_read_tokens: u64,
    #[serde(default)]
    reasoning_tokens: u64,
}

pub struct DshEvalBackend {
    adapter: Arc<dyn AgentAdapter>,
    work_root: PathBuf,
    gateway_root_url: Option<String>,
    price: Option<PriceConfig>,
    verifier: Arc<dyn AcceptanceVerifier>,
    experience: Option<Arc<ExperienceBank>>,
    tools_mcp: Option<PathBuf>,
    python_tools: Option<PathBuf>,
    web_allow_hosts: Vec<String>,
    web_search_url: Option<String>,
    web_search_key_env: Option<String>,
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
        Self::with_agent_adapter(Arc::new(adapter.with_fixed_tools()), work_root, verifier)
    }

    /// 用任意 AgentAdapter 构造（测试和未来可选 CLI 服务后端）。
    pub fn with_agent_adapter(
        adapter: Arc<dyn AgentAdapter>,
        work_root: impl Into<PathBuf>,
        verifier: Arc<dyn AcceptanceVerifier>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            adapter,
            work_root: work_root.into(),
            gateway_root_url: None,
            price: None,
            verifier,
            experience: None,
            tools_mcp: None,
            python_tools: None,
            web_allow_hosts: Vec::new(),
            web_search_url: None,
            web_search_key_env: None,
            fixture_root: None,
            timeout: Duration::from_secs(600),
            http,
        }
    }

    /// B/D 臂使用的冻结经验库。
    pub fn with_experience(mut self, bank: Arc<ExperienceBank>) -> Self {
        self.experience = Some(bank);
        self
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

    /// 给 Worker 的固定工具 MCP 透传 Web allowlist 和受控搜索端点。
    pub fn with_web_access(
        mut self,
        allow_hosts: Vec<String>,
        search_url: Option<String>,
        search_key_env: Option<String>,
    ) -> Self {
        self.web_allow_hosts = allow_hosts;
        self.web_search_url = search_url;
        self.web_search_key_env = search_key_env;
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

    /// 新网关提供的逐调用用量；旧网关卡返回 404/405 时回退到汇总用量。
    async fn fetch_usage_calls(&self, token: &str) -> Result<Option<Vec<GatewayUsageCall>>> {
        let Some(root) = &self.gateway_root_url else {
            return Ok(None);
        };
        let url = format!("{}/v1/usage/calls", root.trim_end_matches('/'));
        let response = self
            .http
            .get(&url)
            .bearer_auth(token)
            .send()
            .await
            .with_context(|| format!("query gateway usage calls at {url}"))?;
        if response.status() == reqwest::StatusCode::NOT_FOUND
            || response.status() == reqwest::StatusCode::METHOD_NOT_ALLOWED
        {
            return Ok(None);
        }
        if !response.status().is_success() {
            bail!("gateway usage calls query failed: {}", response.status());
        }
        response
            .json::<Vec<GatewayUsageCall>>()
            .await
            .map(Some)
            .context("parse gateway usage calls response")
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
        let workspace = fs::canonicalize(&workspace)
            .with_context(|| format!("resolve eval workspace {}", workspace.display()))?;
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
                for host in &self.web_allow_hosts {
                    args.push("--web-allow-host".into());
                    args.push(host.clone());
                }
                if let Some(url) = &self.web_search_url {
                    args.push("--web-search-url".into());
                    args.push(url.clone());
                }
                if let Some(env) = &self.web_search_key_env {
                    args.push("--web-search-key-env".into());
                    args.push(env.clone());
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

        let experience_block =
            match request.arm {
                Arm::Experience => {
                    let bank = self.experience.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("arm B requires a frozen experience bank")
                    })?;
                    bank.prompt_block(
                        &request.task,
                        InjectionMode::TopK,
                        crate::experience::DEFAULT_TOP_K,
                    )
                }
                Arm::SelectiveInjection => {
                    let bank = self.experience.as_ref().ok_or_else(|| {
                        anyhow::anyhow!("arm D requires a frozen experience bank")
                    })?;
                    bank.prompt_block(
                        &request.task,
                        InjectionMode::Selective,
                        crate::experience::DEFAULT_TOP_K,
                    )
                }
                Arm::NoMemory | Arm::EqualBudgetRetry => None,
            };
        let prompt = match experience_block {
            Some(block) => format!("{block}\n{}", request.task.prompt),
            None => request.task.prompt.clone(),
        };

        // C 臂：同一任务工作区内，最多 4 次新会话，共享同一任务预算。
        let max_attempts = match request.arm {
            Arm::EqualBudgetRetry => 4,
            _ => 1,
        };
        let mut attempts = 0u32;
        let mut tokens = TokenUsage::default();
        let mut cost_micros = 0u64;
        let mut cost_components = CostComponents::default();
        let base_enabled = self.price.as_ref().is_some_and(|price| {
            price
                .table
                .price_for_base(&price.provider, &price.model)
                .is_ok()
        });
        let mut base_cost_micros = base_enabled.then_some(0u64);
        let mut base_cost_components = base_enabled.then(CostComponents::default);
        let mut accepted = false;
        let mut success_basis = None;
        let mut failure_class = None;

        while attempts < max_attempts {
            attempts += 1;
            let token = format!("eval-{}", Uuid::new_v4().simple());
            let worker = WorkerRequest {
                bot_id: "eval".into(),
                subtask_id: request.run_id.clone(),
                cwd: workspace.clone(),
                prompt: prompt.clone(),
                system_prompt: EVAL_SYSTEM_PROMPT.into(),
                session_id: None,
                permission: Permission::Write,
                model: None,
                reasoning_effort: None,
                mcp_servers: mcp_servers.clone(),
                env: BTreeMap::from([(TASK_TOKEN_ENV.to_string(), token.clone())]),
            };
            let handle = self
                .adapter
                .start(worker)
                .await
                .context("start eval worker")?;
            let WorkerHandle {
                mut events,
                cancel,
                done,
            } = handle;
            let drain = tokio::spawn(async move { while events.recv().await.is_some() {} });
            let (final_text, execution_error) = match tokio::time::timeout(self.timeout, done).await
            {
                Ok(Ok(result)) => (result.final_text, result.error),
                Ok(Err(error)) => (
                    String::new(),
                    Some(format!("worker result channel closed: {error}")),
                ),
                Err(_) => {
                    cancel.cancel();
                    (String::new(), Some("worker run timed out".to_string()))
                }
            };
            cancel.cancel();
            drain.abort();

            let gateway_usage = self.fetch_usage(&token).await?;
            let gateway_calls = self.fetch_usage_calls(&token).await?;
            let attempt_tokens = token_usage_from_gateway(&gateway_usage);
            let attempt_pricing = price_attempt(
                self.price.as_ref(),
                &gateway_usage,
                gateway_calls.as_deref(),
                base_enabled,
            )?;
            accumulate_tokens(&mut tokens, &attempt_tokens);
            cost_micros = cost_micros.saturating_add(attempt_pricing.actual_micros);
            accumulate_cost_components(&mut cost_components, &attempt_pricing.actual_components);
            if let (Some(total), Some(components), Some(base), Some(base_components)) = (
                base_cost_micros.as_mut(),
                base_cost_components.as_mut(),
                attempt_pricing.base_micros,
                attempt_pricing.base_components,
            ) {
                *total = total.saturating_add(base);
                accumulate_cost_components(components, &base_components);
            }

            let (attempt_accepted, attempt_basis, attempt_failure) =
                if let Some(error) = execution_error {
                    (
                        false,
                        Some("dsh_session_failed".to_string()),
                        Some(format!("dsh_error: {error}")),
                    )
                } else {
                    match self
                        .verifier
                        .verify(&request.task, &workspace, &final_text)
                        .await
                    {
                        Ok(verification) => (
                            verification.accepted,
                            Some(verification.success_basis),
                            verification.failure_class,
                        ),
                        Err(error) => (
                            false,
                            Some("verifier_error".to_string()),
                            Some(format!("verifier_error: {error}")),
                        ),
                    }
                };
            accepted = attempt_accepted;
            success_basis = attempt_basis;
            failure_class = attempt_failure;
            if accepted {
                break;
            }
            // 已经触到主预算后不再开新会话；单次尝试本身可能略微越过预算。
            // 声明了 token 预算时，token 总量是主预算；否则兼容旧的价格预算。
            let budget_exhausted = match request.task.budget_tokens {
                Some(token_budget) => tokens.total >= token_budget,
                None => cost_micros >= request.task.budget_micros,
            };
            if budget_exhausted {
                break;
            }
        }

        // 旧的价格预算耗尽标记；token 预算耗尽由 runner 单独计算。
        let budget_exhausted = !accepted && cost_micros >= request.task.budget_micros;
        Ok(RunOutput {
            outcome: if accepted {
                TaskOutcomeKind::Accepted
            } else {
                TaskOutcomeKind::Failed
            },
            success_basis,
            cost_micros,
            base_cost_micros,
            base_cost_components,
            tokens,
            cost_components,
            wall_ms: started.elapsed().as_millis() as u64,
            human_min: 0.0,
            budget_exhausted,
            attempts,
            failure_class,
        })
    }
}

fn accumulate_tokens(total: &mut TokenUsage, usage: &TokenUsage) {
    total.input_uncached = total.input_uncached.saturating_add(usage.input_uncached);
    total.cache_read = total.cache_read.saturating_add(usage.cache_read);
    total.cache_write = total.cache_write.saturating_add(usage.cache_write);
    total.output_text = total.output_text.saturating_add(usage.output_text);
    total.reasoning = total.reasoning.saturating_add(usage.reasoning);
    total.total = [
        total.input_uncached,
        total.cache_read,
        total.cache_write,
        total.output_text,
        total.reasoning,
    ]
    .into_iter()
    .fold(0u64, u64::saturating_add);
}

fn accumulate_cost_components(total: &mut CostComponents, components: &CostComponents) {
    total.input_uncached = total
        .input_uncached
        .saturating_add(components.input_uncached);
    total.cache_read = total.cache_read.saturating_add(components.cache_read);
    total.cache_write = total.cache_write.saturating_add(components.cache_write);
    total.output = total.output.saturating_add(components.output);
    total.reasoning = total.reasoning.saturating_add(components.reasoning);
    total.tool = total.tool.saturating_add(components.tool);
    total.other = total.other.saturating_add(components.other);
}

fn token_usage_from_gateway(usage: &GatewayUsage) -> TokenUsage {
    token_usage_from_buckets(
        usage.prompt_tokens,
        usage.completion_tokens,
        usage.cache_read_tokens,
        usage.reasoning_tokens,
    )
}

fn token_usage_from_gateway_call(call: &GatewayUsageCall) -> TokenUsage {
    token_usage_from_buckets(
        call.prompt_tokens,
        call.completion_tokens,
        call.cache_read_tokens,
        call.reasoning_tokens,
    )
}

fn token_usage_from_buckets(
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    reasoning_tokens: u64,
) -> TokenUsage {
    let cache_read = cache_read_tokens;
    let input_uncached = prompt_tokens.saturating_sub(cache_read);
    let output_text = completion_tokens.saturating_sub(reasoning_tokens);
    TokenUsage::new(input_uncached, cache_read, 0, output_text, reasoning_tokens)
}

struct AttemptPricing {
    actual_micros: u64,
    actual_components: CostComponents,
    base_micros: Option<u64>,
    base_components: Option<CostComponents>,
}

fn price_attempt(
    price: Option<&PriceConfig>,
    usage: &GatewayUsage,
    calls: Option<&[GatewayUsageCall]>,
    base_enabled: bool,
) -> Result<AttemptPricing> {
    let Some(price) = price else {
        return Ok(AttemptPricing {
            actual_micros: 0,
            actual_components: CostComponents::default(),
            base_micros: None,
            base_components: None,
        });
    };
    let aggregate = token_usage_from_gateway(usage);
    let mut actual_micros = 0u64;
    let mut actual_components = CostComponents::default();
    let mut base_micros = 0u64;
    let mut base_components = CostComponents::default();

    if let Some(calls) = calls.filter(|calls| !calls.is_empty()) {
        for call in calls {
            let tokens = token_usage_from_gateway_call(call);
            let actual = price.table.cost_at_unix_millis(
                &price.provider,
                &price.model,
                tokens,
                call.ts_ms,
            )?;
            actual_micros = actual_micros.saturating_add(actual.amount_micros);
            accumulate_cost_components(&mut actual_components, &actual.components);
            if base_enabled {
                let base = price
                    .table
                    .cost_base(&price.provider, &price.model, tokens)?;
                base_micros = base_micros.saturating_add(base.amount_micros);
                accumulate_cost_components(&mut base_components, &base.components);
            }
        }
    } else {
        let actual = price.table.cost(&price.provider, &price.model, aggregate)?;
        actual_micros = actual.amount_micros;
        actual_components = actual.components;
        if base_enabled {
            let base = price
                .table
                .cost_base(&price.provider, &price.model, aggregate)?;
            base_micros = base.amount_micros;
            base_components = base.components;
        }
    }

    Ok(AttemptPricing {
        actual_micros,
        actual_components,
        base_micros: base_enabled.then_some(base_micros),
        base_components: base_enabled.then_some(base_components),
    })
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
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use sujinn_adapters::DshProviderConfig;
    use sujinn_core::cost::{ModelPrice, PriceSchedule, PriceWindow};
    use sujinn_proto::methods::BackendStatus;
    use tokio::sync::{mpsc, oneshot};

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
            schedule: None,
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

    fn scheduled_price_table() -> PriceTable {
        let model = |time_of_day: Option<&str>, input| ModelPrice {
            provider: "sujinn-gateway".into(),
            model: "sujinn-dev".into(),
            model_version: None,
            input_uncached_micros_per_million_tokens: input,
            cache_read_micros_per_million_tokens: 0,
            cache_write_micros_per_million_tokens: 0,
            output_micros_per_million_tokens: 2_000_000,
            reasoning_micros_per_million_tokens: 2_000_000,
            time_of_day: time_of_day.map(str::to_string),
            service_tier: None,
            notes: None,
        };
        PriceTable {
            id: "scheduled-test".into(),
            currency: "CNY".into(),
            effective_from: "2026-12-28".into(),
            schedule: Some(PriceSchedule {
                utc_offset_minutes: 480,
                weekdays: vec![1, 2, 3, 4, 5],
                peak_windows: vec![
                    PriceWindow {
                        start: "09:00".into(),
                        end: "12:00".into(),
                    },
                    PriceWindow {
                        start: "14:00".into(),
                        end: "18:00".into(),
                    },
                ],
                holidays: vec![],
            }),
            models: vec![
                model(Some("peak"), 2_000_000),
                model(Some("off_peak"), 1_000_000),
                model(None, 1_000_000),
            ],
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

    #[derive(Clone)]
    enum FakeOutcome {
        Final(&'static str),
        Error(&'static str),
    }

    struct ScriptedAdapter {
        outcomes: Mutex<VecDeque<FakeOutcome>>,
        prompts: Mutex<Vec<String>>,
        mcp_servers: Mutex<Vec<Vec<McpServerConfig>>>,
    }

    impl ScriptedAdapter {
        fn new(outcomes: impl IntoIterator<Item = FakeOutcome>) -> Self {
            Self {
                outcomes: Mutex::new(outcomes.into_iter().collect()),
                prompts: Mutex::new(Vec::new()),
                mcp_servers: Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl AgentAdapter for ScriptedAdapter {
        fn id(&self) -> &'static str {
            "scripted"
        }

        async fn detect(&self) -> BackendStatus {
            BackendStatus {
                id: "scripted".into(),
                available: true,
                version: None,
                reason: None,
            }
        }

        async fn start(&self, request: WorkerRequest) -> Result<WorkerHandle> {
            self.prompts.lock().unwrap().push(request.prompt);
            self.mcp_servers.lock().unwrap().push(request.mcp_servers);
            let outcome = self
                .outcomes
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or(FakeOutcome::Final("OK"));
            let (events_tx, events) = mpsc::channel(4);
            let (done_tx, done) = oneshot::channel();
            let cancel = tokio_util::sync::CancellationToken::new();
            tokio::spawn(async move {
                let _ = events_tx.try_send(sujinn_adapters::WorkerEvent::Session {
                    session_id: "scripted-session".into(),
                });
                let (final_text, error) = match outcome {
                    FakeOutcome::Final(text) => (text.to_string(), None),
                    FakeOutcome::Error(error) => (String::new(), Some(error.to_string())),
                };
                let _ = events_tx.try_send(sujinn_adapters::WorkerEvent::Final {
                    text: final_text.clone(),
                });
                let _ = done_tx.send(sujinn_adapters::WorkerResult {
                    session_id: "scripted-session".into(),
                    final_text,
                    error,
                });
            });
            Ok(WorkerHandle {
                events,
                cancel,
                done,
            })
        }
    }

    fn scripted_task() -> EvalTask {
        EvalTask {
            id: "scripted".into(),
            family: "receipt_archive".into(),
            title: "scripted".into(),
            prompt: "请按交通票据归档。".into(),
            input_files: vec![],
            acceptance: "text OK".into(),
            fixture_dir: None,
            acceptance_script: None,
            acceptance_params: serde_json::Value::Null,
            budget_micros: 10_000_000,
            budget_tokens: None,
            base_budget_micros: None,
            kind: crate::TaskKind::Main,
        }
    }

    fn scripted_request(arm: Arm) -> RunRequest {
        RunRequest {
            run_id: "scripted-run".into(),
            task: scripted_task(),
            arm,
            repeat_index: 0,
        }
    }

    fn scripted_backend(
        outcomes: Vec<FakeOutcome>,
    ) -> (tempfile::TempDir, Arc<ScriptedAdapter>, DshEvalBackend) {
        let adapter = Arc::new(ScriptedAdapter::new(outcomes));
        let dir = tempfile::tempdir().unwrap();
        let backend = DshEvalBackend::with_agent_adapter(
            adapter.clone(),
            dir.path().join("runs"),
            Arc::new(ContainsVerifier("OK")),
        );
        (dir, adapter, backend)
    }

    #[tokio::test]
    async fn equal_budget_retry_uses_new_sessions_until_success() {
        let (_dir, adapter, backend) = scripted_backend(vec![
            FakeOutcome::Error("first attempt broke"),
            FakeOutcome::Final("not yet"),
            FakeOutcome::Final("OK"),
        ]);
        let output = backend
            .run(scripted_request(Arm::EqualBudgetRetry))
            .await
            .unwrap();
        assert_eq!(output.outcome, TaskOutcomeKind::Accepted);
        assert_eq!(output.attempts, 3);
        let prompts = adapter.prompts.lock().unwrap().clone();
        assert_eq!(prompts.len(), 3);
        assert!(prompts.iter().all(|prompt| prompt == "请按交通票据归档。"));
    }

    #[tokio::test]
    async fn retry_arm_stops_after_four_attempts() {
        let (_dir, _adapter, backend) = scripted_backend(vec![FakeOutcome::Final("nope"); 5]);
        let output = backend
            .run(scripted_request(Arm::EqualBudgetRetry))
            .await
            .unwrap();
        assert_eq!(output.outcome, TaskOutcomeKind::Failed);
        assert_eq!(output.attempts, 4);
        assert_eq!(output.failure_class.as_deref(), Some("text_mismatch"));
    }

    #[tokio::test]
    async fn memory_arms_require_and_inject_a_bank() {
        let (_dir, _adapter, backend) = scripted_backend(vec![]);
        let error = backend
            .run(scripted_request(Arm::Experience))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("experience bank"), "{error}");
        drop(backend);

        let card = crate::ExperienceCard {
            id: "receipt-card".into(),
            family: "receipt_archive".into(),
            title: "交通票据".into(),
            playbook: "按日期排序，只保留符合范围的票据。".into(),
            trigger_keywords: vec!["交通".into(), "票据".into()],
            source_task_ids: vec![],
            verified_successes: 0,
            harm_rate: 0.0,
            enabled: true,
            last_verified_at: String::new(),
        };
        let bank = Arc::new(crate::ExperienceBank {
            name: "test".into(),
            version: "1".into(),
            description: None,
            cards: vec![card],
        });

        let (_dir, adapter, backend) = scripted_backend(vec![]);
        let backend = backend.with_experience(bank.clone());
        backend
            .run(scripted_request(Arm::Experience))
            .await
            .unwrap();
        let prompt = adapter.prompts.lock().unwrap().remove(0);
        assert!(prompt.contains("<experience>"));
        assert!(prompt.contains("按日期排序"));

        adapter.prompts.lock().unwrap().clear();
        backend
            .run(scripted_request(Arm::SelectiveInjection))
            .await
            .unwrap();
        let prompt = adapter.prompts.lock().unwrap().remove(0);
        assert!(prompt.contains("<experience>"));

        let mut unmatched = scripted_request(Arm::SelectiveInjection);
        unmatched.task.prompt = "请整理文件。".into();
        adapter.prompts.lock().unwrap().clear();
        backend.run(unmatched).await.unwrap();
        let prompt = adapter.prompts.lock().unwrap().remove(0);
        assert!(!prompt.contains("<experience>"));
    }

    #[tokio::test]
    async fn retry_arm_accumulates_cost_and_stops_at_budget() {
        use axum::routing::get;
        use tokio::net::TcpListener;

        let app = axum::Router::new().route(
            "/v1/usage",
            get(|| async {
                axum::Json(serde_json::json!({
                    "prompt_tokens": 1000,
                    "completion_tokens": 100,
                    "cache_read_tokens": 0,
                    "reasoning_tokens": 0
                }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (_dir, _adapter, backend) = scripted_backend(vec![FakeOutcome::Final("nope"); 4]);
        let backend = backend
            .with_gateway(format!("http://{address}"))
            .with_price(PriceConfig {
                provider: "sujinn-gateway".into(),
                model: "sujinn-dev".into(),
                table: price_table(),
            });
        let mut request = scripted_request(Arm::EqualBudgetRetry);
        request.task.budget_micros = 1_500;
        let output = backend.run(request).await.unwrap();
        assert_eq!(output.outcome, TaskOutcomeKind::Failed);
        assert_eq!(output.attempts, 2);
        // 1000 uncached * 1 + 100 output * 2 = 1200 micros per attempt.
        assert_eq!(output.cost_micros, 2_400);
        assert_eq!(output.tokens.input_uncached, 2_000);
        assert_eq!(output.tokens.output_text, 200);
        assert_eq!(output.cost_components.input_uncached, 2_000);
        assert_eq!(output.cost_components.output, 400);
        assert!(output.budget_exhausted);
        server.abort();
    }

    #[tokio::test]
    async fn retry_arm_uses_total_token_budget_when_declared() {
        use axum::routing::get;
        use tokio::net::TcpListener;

        let app = axum::Router::new().route(
            "/v1/usage",
            get(|| async {
                axum::Json(serde_json::json!({
                    "prompt_tokens": 1000,
                    "completion_tokens": 100,
                    "cache_read_tokens": 0,
                    "reasoning_tokens": 0
                }))
            }),
        );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (_dir, _adapter, backend) = scripted_backend(vec![FakeOutcome::Final("nope"); 4]);
        let backend = backend
            .with_gateway(format!("http://{address}"))
            .with_price(PriceConfig {
                provider: "sujinn-gateway".into(),
                model: "sujinn-dev".into(),
                table: price_table(),
            });
        let mut request = scripted_request(Arm::EqualBudgetRetry);
        request.task.budget_micros = 1_000_000;
        request.task.budget_tokens = Some(1_500);
        let output = backend.run(request).await.unwrap();
        assert_eq!(output.outcome, TaskOutcomeKind::Failed);
        assert_eq!(output.attempts, 2);
        assert_eq!(output.tokens.total, 2_200);
        assert!(!output.budget_exhausted);
        server.abort();
    }

    #[tokio::test]
    async fn prices_each_gateway_call_at_its_own_timestamp() {
        use axum::routing::get;
        use tokio::net::TcpListener;

        let app = axum::Router::new()
            .route(
                "/v1/usage",
                get(|| async {
                    axum::Json(serde_json::json!({
                        "prompt_tokens": 1_000_000,
                        "completion_tokens": 0,
                        "cache_read_tokens": 0,
                        "reasoning_tokens": 0
                    }))
                }),
            )
            .route(
                "/v1/usage/calls",
                get(|| async {
                    axum::Json(serde_json::json!([
                        {
                            "ts_ms": 1_797_818_400_000_i64,
                            "prompt_tokens": 500_000,
                            "completion_tokens": 0,
                            "cache_read_tokens": 0,
                            "reasoning_tokens": 0
                        },
                        {
                            "ts_ms": 1_797_827_400_000_i64,
                            "prompt_tokens": 500_000,
                            "completion_tokens": 0,
                            "cache_read_tokens": 0,
                            "reasoning_tokens": 0
                        }
                    ]))
                }),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });

        let (_dir, _adapter, backend) = scripted_backend(vec![FakeOutcome::Final("ok")]);
        let backend = backend
            .with_gateway(format!("http://{address}"))
            .with_price(PriceConfig {
                provider: "sujinn-gateway".into(),
                model: "sujinn-dev".into(),
                table: scheduled_price_table(),
            });
        let output = backend.run(scripted_request(Arm::NoMemory)).await.unwrap();
        assert_eq!(output.cost_micros, 1_500_000);
        assert_eq!(output.cost_components.input_uncached, 1_500_000);
        assert_eq!(output.base_cost_micros, Some(1_000_000));
        assert_eq!(
            output
                .base_cost_components
                .as_ref()
                .map(|components| components.input_uncached),
            Some(1_000_000)
        );
        server.abort();
    }

    #[tokio::test]
    async fn web_allowlist_is_passed_to_the_tool_mcp() {
        let (dir, adapter, backend) = scripted_backend(vec![]);
        let fake_mcp = dir.path().join("sujinn-tools-mcp");
        std::fs::write(&fake_mcp, "#!/bin/sh\n").unwrap();
        let backend = backend.with_tool_mcp(fake_mcp, None).with_web_access(
            vec!["example.com".into()],
            Some("https://search.example.com/q".into()),
            Some("SEARCH_KEY".into()),
        );
        backend.run(scripted_request(Arm::NoMemory)).await.unwrap();
        let servers = adapter.mcp_servers.lock().unwrap().remove(0);
        let McpServerConfig::Stdio { args, .. } = &servers[0];
        let pairs: Vec<(&str, &str)> = args
            .chunks(2)
            .filter_map(|chunk| Some((chunk.first()?.as_str(), chunk.get(1)?.as_str())))
            .collect();
        assert!(pairs.contains(&("--web-allow-host", "example.com")));
        assert!(pairs.contains(&("--web-search-url", "https://search.example.com/q")));
        assert!(pairs.contains(&("--web-search-key-env", "SEARCH_KEY")));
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
                budget_tokens: None,
                base_budget_micros: None,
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
                budget_tokens: None,
                base_budget_micros: None,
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
            budget_tokens: None,
            base_budget_micros: None,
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
