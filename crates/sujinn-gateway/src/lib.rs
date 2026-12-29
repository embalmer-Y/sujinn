//! sujinn 开发模型网关。
//!
//! R0 先提供 OpenAI Chat Completions 兼容入口：
//! - 无 upstream 时为确定性 mock，用于手机/DSH 离线联调；
//! - 有 upstream 时透传 Chat Completions（含 SSE）；
//! - 按 `Authorization: Bearer <token>` 归集用量，token 只存 SHA-256；
//!   `/v1/usage` 给汇总，`/v1/usage/calls` 给逐次调用（含请求开始时间）。
//! - 开发/本地模式下可按任务签发短期、带模型和预算上限的任务令牌，并在新
//!   模型调用前检查累计模型成本；原始 token 只返回一次、库中只存哈希。
//!
//! 这是开发网关，不是生产云控制面：任务令牌管理接口和预算检查只用于
//! 本地/测试；生产仍需账号鉴权、KMS、限流、撤销与账单对账。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sujinn_core::cost::{PriceTable, TokenUsage};
use tokio::sync::mpsc;
use uuid::Uuid;

pub mod ledger;

pub use ledger::{TaskTokenRecord, UsageCall, UsageLedger, UsageTotals};

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCounts {
    #[serde(default)]
    pub prompt_tokens: u64,
    #[serde(default)]
    pub completion_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub cache_read_tokens: u64,
    #[serde(default)]
    pub reasoning_tokens: u64,
}

impl UsageCounts {
    pub fn from_usage_value(usage: &Value) -> Option<Self> {
        if !usage.is_object() {
            return None;
        }
        let prompt = usage
            .get("prompt_tokens")
            .or_else(|| usage.get("input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let completion = usage
            .get("completion_tokens")
            .or_else(|| usage.get("output_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total = usage
            .get("total_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(prompt.saturating_add(completion));
        let cache_read = usage
            .pointer("/prompt_tokens_details/cached_tokens")
            .or_else(|| usage.get("prompt_cache_hit_tokens"))
            .or_else(|| usage.get("cache_read_input_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let reasoning = usage
            .pointer("/completion_tokens_details/reasoning_tokens")
            .or_else(|| usage.get("reasoning_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        Some(Self {
            prompt_tokens: prompt,
            completion_tokens: completion,
            total_tokens: total,
            cache_read_tokens: cache_read,
            reasoning_tokens: reasoning,
        })
    }

    pub fn mock(prompt_tokens: u64, completion_tokens: u64) -> Self {
        Self {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens.saturating_add(completion_tokens),
            cache_read_tokens: 0,
            reasoning_tokens: 0,
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "prompt_tokens": self.prompt_tokens,
            "completion_tokens": self.completion_tokens,
            "total_tokens": self.total_tokens,
            "prompt_tokens_details": {
                "cached_tokens": self.cache_read_tokens
            },
            "completion_tokens_details": {
                "reasoning_tokens": self.reasoning_tokens
            }
        })
    }
}

/// 从非流式 Chat Completions 响应中提取 usage。
pub fn extract_usage_from_response(value: &Value) -> Option<UsageCounts> {
    UsageCounts::from_usage_value(value.get("usage")?)
}

/// 从 SSE 字节中提取最后一个 usage 对象。
pub fn extract_usage_from_sse(bytes: &[u8]) -> Option<UsageCounts> {
    let text = String::from_utf8_lossy(bytes);
    let mut usage = None;
    for line in text.lines() {
        let Some(data) = line.trim().strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data.is_empty() || data == "[DONE]" {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(data) else {
            continue;
        };
        if let Some(counts) = extract_usage_from_response(&value) {
            usage = Some(counts);
        }
    }
    usage
}

#[derive(Debug, Clone)]
pub struct GatewayConfig {
    pub model: String,
    pub mock_reply: String,
    pub upstream_base_url: Option<String>,
    pub upstream_api_key: Option<String>,
    /// 任务令牌管理接口的本地开发密钥（`X-Sujinn-Admin`）。生产云控制面由
    /// 账号/订阅与 App 的 token proxy 取代；未配置时管理接口关闭。
    pub task_token_admin: Option<String>,
    /// 用于估算任务令牌已花费金额的价格表。只有配置价格表的网关才允许签发
    /// 计预算的任务令牌。
    pub pricing: Option<GatewayPricing>,
    /// true 时拒绝所有未在网关登记的任务令牌（生产路径）；false 兼容旧 eval
    /// 的无预算原始 token。
    pub require_task_tokens: bool,
    /// Mock 模式下的脚本化工具调用；第一次请求返回工具调用，看到 tool
    /// 结果后返回 `mock_reply`。仅用于开发/集成测试。
    pub mock_tool_call: Option<MockToolCall>,
}

#[derive(Debug, Clone)]
pub struct GatewayPricing {
    /// 价格表里的 provider 名称（例如 `shengsuanyun` 或 `sujinn-gateway`）。
    pub provider: String,
    pub table: PriceTable,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            model: "sujinn-dev".into(),
            mock_reply: "sujinn dev gateway mock reply".into(),
            upstream_base_url: None,
            upstream_api_key: None,
            task_token_admin: None,
            pricing: None,
            require_task_tokens: false,
            mock_tool_call: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MockToolCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Clone)]
pub struct GatewayState {
    config: Arc<GatewayConfig>,
    ledger: UsageLedger,
    http: reqwest::Client,
}

impl GatewayState {
    pub fn new(config: GatewayConfig, ledger: UsageLedger) -> anyhow::Result<Self> {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(180))
            .no_proxy()
            .build()?;
        Ok(Self {
            config: Arc::new(config),
            ledger,
            http,
        })
    }

    pub fn config(&self) -> &GatewayConfig {
        &self.config
    }

    /// 累计某个任务令牌已发生的模型成本。按逐次调用时间和实际峰谷价计费，
    /// 与 eval 的 `cost_micros` 口径一致。
    fn spent_micros(&self, token_hash: &str) -> anyhow::Result<u64> {
        let pricing = self
            .config
            .pricing
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("gateway pricing is not configured"))?;
        let calls = self.ledger.calls(token_hash)?;
        let mut total = 0u64;
        for call in calls {
            let usage = token_usage_from_buckets(
                call.prompt_tokens,
                call.completion_tokens,
                call.cache_read_tokens,
                call.reasoning_tokens,
            );
            let cost = pricing.table.cost_at_unix_millis(
                &pricing.provider,
                &call.model,
                usage,
                call.ts_ms,
            )?;
            total = total.saturating_add(cost.amount_micros);
        }
        Ok(total)
    }

    /// 模型调用前的任务令牌检查。返回 `Ok(None)` 表示旧的无预算 token；
    /// `Ok(Some(record))` 表示已登记、需要按任务约束的 token。
    fn authorize_model_call(
        &self,
        token: &str,
        model: &str,
    ) -> std::result::Result<Option<TaskTokenRecord>, Response> {
        let token_hash = hash_token(token);
        let record = match self.ledger.task_token(&token_hash) {
            Ok(record) => record,
            Err(error) => {
                return Err(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("failed to read task token: {error}"),
                ));
            }
        };
        let Some(record) = record else {
            if self.config.require_task_tokens {
                return Err(error_response(
                    StatusCode::UNAUTHORIZED,
                    "task token is not registered",
                ));
            }
            return Ok(None);
        };
        if record.revoked_at_ms.is_some() {
            return Err(error_response(
                StatusCode::UNAUTHORIZED,
                "task token is revoked",
            ));
        }
        if now_ms() >= record.expires_at_ms {
            return Err(error_response(
                StatusCode::UNAUTHORIZED,
                "task token is expired",
            ));
        }
        if !record.models.iter().any(|allowed| allowed == model) {
            return Err(error_response_with_type(
                StatusCode::FORBIDDEN,
                "model_not_allowed",
                &format!("model {model} is not allowed for this task token"),
            ));
        }
        let spent = match self.spent_micros(&token_hash) {
            Ok(spent) => spent,
            Err(error) => {
                return Err(error_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    &format!("failed to price task usage: {error}"),
                ));
            }
        };
        if spent >= record.budget_micros {
            return Err(error_response_with_type(
                StatusCode::PAYMENT_REQUIRED,
                "budget_exhausted",
                &format!(
                    "task token budget exhausted: spent {spent} >= budget {} micros",
                    record.budget_micros
                ),
            ));
        }
        Ok(Some(record))
    }
}

pub fn router(state: GatewayState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/usage", get(usage))
        .route("/v1/usage/calls", get(usage_calls))
        .route("/v1/task-tokens", post(mint_task_token))
        .route("/v1/task-tokens/current", get(current_task_token))
        .route("/v1/task-tokens/{token_id}", delete(revoke_task_token))
        .with_state(state)
}

async fn healthz() -> &'static str {
    "ok"
}

async fn models(State(state): State<GatewayState>) -> Json<Value> {
    Json(json!({
        "object": "list",
        "data": [{
            "id": state.config.model,
            "object": "model",
            "created": now_seconds(),
            "owned_by": "sujinn"
        }]
    }))
}

async fn usage(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return error_response(StatusCode::UNAUTHORIZED, "missing Bearer token");
    };
    match state.ledger.totals(&hash_token(token)) {
        Ok(totals) => Json(totals).into_response(),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

async fn usage_calls(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return error_response(StatusCode::UNAUTHORIZED, "missing Bearer token");
    };
    match state.ledger.calls(&hash_token(token)) {
        Ok(calls) => Json(calls).into_response(),
        Err(error) => error_response(StatusCode::INTERNAL_SERVER_ERROR, &error.to_string()),
    }
}

const TASK_TOKEN_ADMIN_HEADER: &str = "x-sujinn-admin";
const MAX_TASK_TOKEN_TTL_SECONDS: u64 = 86_400;
const MAX_TASK_TOKEN_BUDGET_MICROS: u64 = 1_000_000_000_000;
const MAX_TASK_TOKEN_MODELS: usize = 8;

fn default_task_token_ttl_seconds() -> u64 {
    600
}

#[derive(Debug, Deserialize)]
pub struct MintTaskTokenRequest {
    pub task_id: String,
    pub purpose: String,
    pub models: Vec<String>,
    pub budget_micros: u64,
    #[serde(default = "default_task_token_ttl_seconds")]
    pub ttl_seconds: u64,
}

#[derive(Debug, Serialize)]
struct MintedTaskToken {
    /// 原始 token 只在这里返回一次；数据库仅保存 SHA-256。
    token: String,
    #[serde(flatten)]
    record: TaskTokenRecord,
}

#[derive(Debug, Serialize)]
struct TaskTokenStatus {
    #[serde(flatten)]
    record: TaskTokenRecord,
    spent_micros: u64,
    remaining_micros: u64,
    expired: bool,
    valid: bool,
}

fn task_token_admin_allowed(state: &GatewayState, headers: &HeaderMap) -> bool {
    let Some(expected) = state.config.task_token_admin.as_deref() else {
        return false;
    };
    headers
        .get(TASK_TOKEN_ADMIN_HEADER)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|provided| provided == expected)
}

fn task_token_admin_error(state: &GatewayState, headers: &HeaderMap) -> Option<Response> {
    if state.config.task_token_admin.is_none() {
        return Some(error_response(
            StatusCode::FORBIDDEN,
            "task token admin is not configured",
        ));
    }
    if !task_token_admin_allowed(state, headers) {
        return Some(error_response(
            StatusCode::UNAUTHORIZED,
            "invalid task token admin credential",
        ));
    }
    None
}

async fn mint_task_token(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(request): Json<MintTaskTokenRequest>,
) -> Response {
    if let Some(response) = task_token_admin_error(&state, &headers) {
        return response;
    }
    let Some(pricing) = state.config.pricing.as_ref() else {
        return error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "gateway pricing is not configured; metered task tokens are unavailable",
        );
    };
    let task_id = request.task_id.trim().to_string();
    let purpose = request.purpose.trim().to_string();
    if task_id.is_empty() || task_id.chars().count() > 128 {
        return error_response(
            StatusCode::BAD_REQUEST,
            "task_id must be 1..=128 characters",
        );
    }
    if purpose.is_empty() || purpose.chars().count() > 64 {
        return error_response(StatusCode::BAD_REQUEST, "purpose must be 1..=64 characters");
    }
    if request.budget_micros == 0 || request.budget_micros > MAX_TASK_TOKEN_BUDGET_MICROS {
        return error_response(
            StatusCode::BAD_REQUEST,
            "budget_micros must be positive and below the gateway limit",
        );
    }
    if request.ttl_seconds == 0 || request.ttl_seconds > MAX_TASK_TOKEN_TTL_SECONDS {
        return error_response(StatusCode::BAD_REQUEST, "ttl_seconds must be 1..=86400");
    }
    if request.models.is_empty() || request.models.len() > MAX_TASK_TOKEN_MODELS {
        return error_response(
            StatusCode::BAD_REQUEST,
            "models must contain 1..=8 model names",
        );
    }
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for model in request.models {
        let model = model.trim().to_string();
        if model.is_empty() || model.chars().count() > 128 {
            return error_response(
                StatusCode::BAD_REQUEST,
                "model name must be 1..=128 characters",
            );
        }
        if pricing.table.price_for(&pricing.provider, &model).is_err() {
            return error_response(
                StatusCode::BAD_REQUEST,
                &format!(
                    "no price for {}/{} in gateway price table",
                    pricing.provider, model
                ),
            );
        }
        if seen.insert(model.clone()) {
            models.push(model);
        }
    }

    let token = format!(
        "sjt_{}_{}",
        Uuid::new_v4().simple(),
        Uuid::new_v4().simple()
    );
    let token_id = format!("tok_{}", Uuid::new_v4().simple());
    let issued_at_ms = now_ms();
    let expires_at_ms = issued_at_ms.saturating_add(
        i64::try_from(request.ttl_seconds.saturating_mul(1000)).unwrap_or(i64::MAX),
    );
    let record = TaskTokenRecord {
        token_id: token_id.clone(),
        task_id,
        purpose,
        models,
        budget_micros: request.budget_micros,
        issued_at_ms,
        expires_at_ms,
        revoked_at_ms: None,
    };
    if let Err(error) = state.ledger.insert_task_token(&hash_token(&token), &record) {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("failed to store task token: {error}"),
        );
    }
    (StatusCode::CREATED, Json(MintedTaskToken { token, record })).into_response()
}

async fn current_task_token(State(state): State<GatewayState>, headers: HeaderMap) -> Response {
    let Some(token) = bearer_token(&headers) else {
        return error_response(StatusCode::UNAUTHORIZED, "missing Bearer token");
    };
    let token_hash = hash_token(token);
    let record = match state.ledger.task_token(&token_hash) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return error_response(StatusCode::NOT_FOUND, "task token is not registered");
        }
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("failed to read task token: {error}"),
            );
        }
    };
    let spent_micros = match state.spent_micros(&token_hash) {
        Ok(spent) => spent,
        Err(error) => {
            return error_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                &format!("failed to price task usage: {error}"),
            );
        }
    };
    let expired = now_ms() >= record.expires_at_ms;
    let valid = !expired && record.revoked_at_ms.is_none() && spent_micros < record.budget_micros;
    let remaining_micros = record.budget_micros.saturating_sub(spent_micros);
    Json(TaskTokenStatus {
        record,
        spent_micros,
        remaining_micros,
        expired,
        valid,
    })
    .into_response()
}

async fn revoke_task_token(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Path(token_id): Path<String>,
) -> Response {
    if let Some(response) = task_token_admin_error(&state, &headers) {
        return response;
    }
    match state.ledger.revoke_task_token(&token_id, now_ms()) {
        Ok(true) => Json(json!({
            "token_id": token_id,
            "revoked": true
        }))
        .into_response(),
        Ok(false) => error_response(
            StatusCode::NOT_FOUND,
            "active task token not found for that token_id",
        ),
        Err(error) => error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("failed to revoke task token: {error}"),
        ),
    }
}

async fn chat_completions(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Response {
    let Some(token) = bearer_token(&headers).map(str::to_string) else {
        return error_response(StatusCode::UNAUTHORIZED, "missing Bearer token");
    };
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or(&state.config.model)
        .to_string();
    if let Err(response) = state.authorize_model_call(&token, &model) {
        return response;
    }
    if let Some(base_url) = state.config.upstream_base_url.clone() {
        return proxy_chat(&state, &token, &model, &mut body, &base_url).await;
    }
    mock_chat(&state, &token, &model, &body)
}

fn mock_chat(state: &GatewayState, token: &str, model: &str, body: &Value) -> Response {
    let started_at_ms = now_ms();
    let reply = &state.config.mock_reply;
    let prompt_tokens = approx_tokens(&body.to_string());
    let completion_tokens = approx_tokens(reply);
    let usage = UsageCounts::mock(prompt_tokens, completion_tokens);
    if let Err(error) = state.ledger.record(
        &hash_token(token),
        model,
        &usage,
        Some(&usage.to_json()),
        started_at_ms,
    ) {
        return error_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("failed to record usage: {error}"),
        );
    }
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    let has_tool_result = body
        .get("messages")
        .and_then(Value::as_array)
        .is_some_and(|messages| {
            messages
                .iter()
                .any(|message| message.get("role").and_then(Value::as_str) == Some("tool"))
        });
    if let Some(tool) = &state.config.mock_tool_call
        && !has_tool_result
    {
        return mock_tool_chat(model, reply, tool, &usage, stream);
    }
    if !stream {
        return Json(json!({
            "id": format!("chatcmpl-{}", Uuid::new_v4()),
            "object": "chat.completion",
            "created": now_seconds(),
            "model": model,
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": reply},
                "finish_reason": "stop"
            }],
            "usage": usage.to_json()
        }))
        .into_response();
    }

    let id = format!("chatcmpl-{}", Uuid::new_v4());
    let created = now_seconds();
    let chunks = [
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "delta": {"role": "assistant", "content": reply},
                "finish_reason": null
            }]
        }),
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "delta": {},
                "finish_reason": "stop"
            }]
        }),
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [],
            "usage": usage.to_json()
        }),
    ];
    let events: Vec<Result<Event, std::io::Error>> = chunks
        .into_iter()
        .map(|chunk| Ok(Event::default().data(chunk.to_string())))
        .chain(std::iter::once(Ok(Event::default().data("[DONE]"))))
        .collect();
    Sse::new(futures_util::stream::iter(events)).into_response()
}

fn mock_tool_chat(
    model: &str,
    _reply: &str,
    tool: &MockToolCall,
    usage: &UsageCounts,
    stream: bool,
) -> Response {
    let id = format!("chatcmpl-{}", Uuid::new_v4());
    let created = now_seconds();
    let call_id = format!("call_{}", Uuid::new_v4().simple());
    let arguments = tool.arguments.to_string();
    if !stream {
        return Json(json!({
            "id": id,
            "object": "chat.completion",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "message": {
                    "role": "assistant",
                    "content": null,
                    "tool_calls": [{
                        "id": call_id,
                        "type": "function",
                        "function": {"name": tool.name, "arguments": arguments}
                    }]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": usage.to_json()
        }))
        .into_response();
    }
    let chunks = [
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "delta": {
                    "role": "assistant",
                    "tool_calls": [{
                        "index": 0,
                        "id": call_id,
                        "type": "function",
                        "function": {"name": tool.name, "arguments": arguments}
                    }]
                },
                "finish_reason": null
            }]
        }),
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [{
                "index": 0,
                "delta": {},
                "finish_reason": "tool_calls"
            }]
        }),
        json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "choices": [],
            "usage": usage.to_json()
        }),
    ];
    let events: Vec<Result<Event, std::io::Error>> = chunks
        .into_iter()
        .map(|chunk| Ok(Event::default().data(chunk.to_string())))
        .chain(std::iter::once(Ok(Event::default().data("[DONE]"))))
        .collect();
    Sse::new(futures_util::stream::iter(events)).into_response()
}

async fn proxy_chat(
    state: &GatewayState,
    token: &str,
    model: &str,
    body: &mut Value,
    base_url: &str,
) -> Response {
    let started_at_ms = now_ms();
    let stream = body.get("stream").and_then(Value::as_bool).unwrap_or(false);
    if stream && let Some(object) = body.as_object_mut() {
        let options = object.entry("stream_options").or_insert_with(|| json!({}));
        if let Some(options) = options.as_object_mut() {
            options.insert("include_usage".into(), Value::Bool(true));
        }
    }
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let mut request = state.http.post(url).json(body);
    if let Some(api_key) = &state.config.upstream_api_key {
        request = request.bearer_auth(api_key);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return error_response(
                StatusCode::BAD_GATEWAY,
                &format!("upstream request failed: {error}"),
            );
        }
    };
    if !response.status().is_success() {
        let status =
            StatusCode::from_u16(response.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
        let text = response.text().await.unwrap_or_default();
        return (status, text).into_response();
    }

    let token_hash = hash_token(token);
    if !stream {
        let value: Value = match response.json().await {
            Ok(value) => value,
            Err(error) => {
                return error_response(
                    StatusCode::BAD_GATEWAY,
                    &format!("invalid upstream JSON: {error}"),
                );
            }
        };
        if let Some(usage) = extract_usage_from_response(&value)
            && let Err(error) = state.ledger.record(
                &token_hash,
                model,
                &usage,
                value.get("usage"),
                started_at_ms,
            )
        {
            tracing::error!("failed to record upstream usage: {error}");
        }
        return Json(value).into_response();
    }

    let (tx, rx) = mpsc::channel::<Result<bytes::Bytes, std::io::Error>>(32);
    let ledger = state.ledger.clone();
    let token_hash_for_task = token_hash;
    let model_for_task = model.to_string();
    tokio::spawn(async move {
        let mut upstream = response.bytes_stream();
        let mut buffer = Vec::new();
        while let Some(item) = upstream.next().await {
            match item {
                Ok(bytes) => {
                    buffer.extend_from_slice(&bytes);
                    if tx.send(Ok(bytes)).await.is_err() {
                        break;
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(std::io::Error::other(error))).await;
                    break;
                }
            }
        }
        if let Some(usage) = extract_usage_from_sse(&buffer)
            && let Err(error) = ledger.record(
                &token_hash_for_task,
                &model_for_task,
                &usage,
                None,
                started_at_ms,
            )
        {
            tracing::error!("failed to record streaming usage: {error}");
        }
    });
    let body_stream = futures_util::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, "text/event-stream")
        .body(Body::from_stream(body_stream))
        .unwrap_or_else(|_| error_response(StatusCode::INTERNAL_SERVER_ERROR, "build response"))
}

fn approx_tokens(text: &str) -> u64 {
    text.chars().count() as u64 / 4 + 1
}

/// 把供应商 usage 转成 `usage.recorded` 的互斥五桶；`prompt_tokens` 含缓存
/// 读，`completion_tokens` 含 reasoning。
fn token_usage_from_buckets(
    prompt_tokens: u64,
    completion_tokens: u64,
    cache_read_tokens: u64,
    reasoning_tokens: u64,
) -> TokenUsage {
    TokenUsage::new(
        prompt_tokens.saturating_sub(cache_read_tokens),
        cache_read_tokens,
        0,
        completion_tokens.saturating_sub(reasoning_tokens),
        reasoning_tokens,
    )
}

pub fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    hex::encode(digest)
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let token = token.trim();
    (!token.is_empty()).then_some(token)
}

fn error_response(status: StatusCode, message: &str) -> Response {
    error_response_with_type(status, "gateway_error", message)
}

fn error_response_with_type(status: StatusCode, kind: &str, message: &str) -> Response {
    (
        status,
        Json(json!({
            "error": {
                "message": message,
                "type": kind
            }
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;
    use serde_json::json;
    use tokio::net::TcpListener;
    use tokio::task::JoinHandle;

    #[test]
    fn extracts_usage_with_cache_and_reasoning() {
        let value = json!({
            "usage": {
                "prompt_tokens": 10,
                "completion_tokens": 5,
                "total_tokens": 15,
                "prompt_tokens_details": {"cached_tokens": 3},
                "completion_tokens_details": {"reasoning_tokens": 2}
            }
        });
        let usage = extract_usage_from_response(&value).unwrap();
        assert_eq!(usage.prompt_tokens, 10);
        assert_eq!(usage.completion_tokens, 5);
        assert_eq!(usage.total_tokens, 15);
        assert_eq!(usage.cache_read_tokens, 3);
        assert_eq!(usage.reasoning_tokens, 2);
    }

    #[test]
    fn extracts_last_usage_from_sse() {
        let bytes = b"data: {\"choices\":[{\"delta\":{\"content\":\"x\"}}]}\n\ndata: {\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":2,\"total_tokens\":6}}\n\ndata: [DONE]\n\n";
        let usage = extract_usage_from_sse(bytes).unwrap();
        assert_eq!(usage.prompt_tokens, 4);
        assert_eq!(usage.completion_tokens, 2);
    }

    async fn serve(state: GatewayState) -> (SocketAddr, JoinHandle<()>) {
        serve_app(router(state)).await
    }

    async fn serve_app(app: Router) -> (SocketAddr, JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (address, handle)
    }

    async fn upstream_json() -> Json<Value> {
        Json(json!({
            "id": "up-1",
            "object": "chat.completion",
            "model": "mock-model",
            "choices": [{
                "index": 0,
                "message": {"role": "assistant", "content": "upstream reply"},
                "finish_reason": "stop"
            }],
            "usage": {
                "prompt_tokens": 11,
                "completion_tokens": 7,
                "total_tokens": 18
            }
        }))
    }

    async fn upstream_sse() -> impl IntoResponse {
        (
            [(CONTENT_TYPE, "text/event-stream")],
            "data: {\"choices\":[{\"delta\":{\"content\":\"upstream sse\"}}]}\n\ndata: {\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":4,\"total_tokens\":13}}\n\ndata: [DONE]\n\n",
        )
    }

    fn task_token_price_table() -> PriceTable {
        PriceTable {
            id: "gateway-test".into(),
            currency: "CNY".into(),
            effective_from: "2026-12-29".into(),
            schedule: None,
            models: ["mock-model", "other-model"]
                .into_iter()
                .map(|model| sujinn_core::cost::ModelPrice {
                    provider: "sujinn-gateway".into(),
                    model: model.into(),
                    model_version: None,
                    input_uncached_micros_per_million_tokens: 1_000_000,
                    cache_read_micros_per_million_tokens: 0,
                    cache_write_micros_per_million_tokens: 0,
                    output_micros_per_million_tokens: 1_000_000,
                    reasoning_micros_per_million_tokens: 0,
                    time_of_day: None,
                    service_tier: None,
                    notes: None,
                })
                .collect(),
        }
    }

    fn token_gateway(require_task_tokens: bool) -> (GatewayState, UsageLedger) {
        let ledger = UsageLedger::open_in_memory().unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                model: "mock-model".into(),
                mock_reply: "mock answer".into(),
                task_token_admin: Some("admin-secret".into()),
                pricing: Some(GatewayPricing {
                    provider: "sujinn-gateway".into(),
                    table: task_token_price_table(),
                }),
                require_task_tokens,
                ..GatewayConfig::default()
            },
            ledger.clone(),
        )
        .unwrap();
        (state, ledger)
    }

    async fn mint_token(
        client: &reqwest::Client,
        address: SocketAddr,
        budget_micros: u64,
        models: &[&str],
    ) -> Value {
        let response = client
            .post(format!("http://{address}/v1/task-tokens"))
            .header(TASK_TOKEN_ADMIN_HEADER, "admin-secret")
            .json(&json!({
                "task_id": "task-1",
                "purpose": "task",
                "models": models,
                "budget_micros": budget_micros,
                "ttl_seconds": 300
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CREATED);
        response.json().await.unwrap()
    }

    #[tokio::test]
    async fn mock_gateway_records_usage_and_supports_streaming() {
        let dir = tempfile::tempdir().unwrap();
        let ledger = UsageLedger::open(dir.path().join("usage.db")).unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                model: "mock-model".into(),
                mock_reply: "mock answer".into(),
                ..GatewayConfig::default()
            },
            ledger.clone(),
        )
        .unwrap();
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();

        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .bearer_auth("run-1")
            .json(&json!({
                "model": "mock-model",
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["choices"][0]["message"]["content"], "mock answer");

        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .bearer_auth("run-1")
            .json(&json!({
                "model": "mock-model",
                "stream": true,
                "messages": [{"role": "user", "content": "hello again"}]
            }))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let text = response.text().await.unwrap();
        assert!(text.contains("[DONE]"));

        let totals = ledger.totals(&hash_token("run-1")).unwrap();
        assert_eq!(totals.calls, 2);
        assert!(totals.prompt_tokens > 0);
        assert!(totals.completion_tokens > 0);

        let response = client
            .get(format!("http://{address}/v1/usage"))
            .bearer_auth("run-1")
            .send()
            .await
            .unwrap();
        let usage: UsageTotals = response.json().await.unwrap();
        assert_eq!(usage.calls, 2);

        let response = client
            .get(format!("http://{address}/v1/usage/calls"))
            .bearer_auth("run-1")
            .send()
            .await
            .unwrap();
        let calls: Vec<UsageCall> = response.json().await.unwrap();
        assert_eq!(calls.len(), 2);
        assert!(calls.iter().all(|call| call.ts_ms > 0));
        assert_eq!(
            calls.iter().map(|call| call.total_tokens).sum::<u64>(),
            usage.total_tokens
        );
        server.abort();
    }

    #[tokio::test]
    async fn task_token_budget_rejects_new_model_calls() {
        let (state, _ledger) = token_gateway(false);
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let minted = mint_token(&client, address, 1, &["mock-model"]).await;
        let token = minted["token"].as_str().unwrap().to_string();
        assert_eq!(minted["task_id"], "task-1");
        assert_eq!(minted["budget_micros"], 1);
        assert!(
            minted["expires_at_ms"].as_i64().unwrap() > minted["issued_at_ms"].as_i64().unwrap()
        );

        let call = |token: String| {
            client
                .post(format!("http://{address}/v1/chat/completions"))
                .bearer_auth(token)
                .json(&json!({
                    "model": "mock-model",
                    "messages": [{"role": "user", "content": "hello"}]
                }))
                .send()
        };
        let response = call(token.clone()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let response = call(token.clone()).await.unwrap();
        assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["type"], "budget_exhausted");

        let status = client
            .get(format!("http://{address}/v1/task-tokens/current"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(status.status(), StatusCode::OK);
        let status: Value = status.json().await.unwrap();
        assert!(status["spent_micros"].as_u64().unwrap() > 1);
        assert_eq!(status["remaining_micros"], 0);
        assert_eq!(status["valid"], false);

        // 逐次调用账本 × 价格表 == 任务令牌状态里的已花费金额。
        let calls: Vec<UsageCall> = client
            .get(format!("http://{address}/v1/usage/calls"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(calls.len(), 1);
        let table = task_token_price_table();
        let mut expected = 0u64;
        for call in &calls {
            let usage = token_usage_from_buckets(
                call.prompt_tokens,
                call.completion_tokens,
                call.cache_read_tokens,
                call.reasoning_tokens,
            );
            expected = expected.saturating_add(
                table
                    .cost_at_unix_millis("sujinn-gateway", &call.model, usage, call.ts_ms)
                    .unwrap()
                    .amount_micros,
            );
        }
        assert_eq!(status["spent_micros"].as_u64().unwrap(), expected);

        // 模型 token 不能调用管理接口。
        let response = client
            .post(format!("http://{address}/v1/task-tokens"))
            .header(TASK_TOKEN_ADMIN_HEADER, &token)
            .json(&json!({
                "task_id": "other",
                "purpose": "task",
                "models": ["mock-model"],
                "budget_micros": 100,
                "ttl_seconds": 60
            }))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        server.abort();
    }

    #[tokio::test]
    async fn revoked_expired_and_unlisted_model_tokens_are_rejected() {
        let (state, ledger) = token_gateway(true);
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let call = |token: &str| {
            client
                .post(format!("http://{address}/v1/chat/completions"))
                .bearer_auth(token)
                .json(&json!({
                    "model": "mock-model",
                    "messages": [{"role": "user", "content": "hello"}]
                }))
                .send()
        };

        let minted = mint_token(&client, address, 1_000_000, &["mock-model"]).await;
        let token = minted["token"].as_str().unwrap().to_string();
        let token_id = minted["token_id"].as_str().unwrap().to_string();
        assert_eq!(call(&token).await.unwrap().status(), StatusCode::OK);
        let response = client
            .delete(format!("http://{address}/v1/task-tokens/{token_id}"))
            .header(TASK_TOKEN_ADMIN_HEADER, "admin-secret")
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            call(&token).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        let minted = mint_token(&client, address, 1_000_000, &["other-model"]).await;
        let token = minted["token"].as_str().unwrap().to_string();
        assert_eq!(call(&token).await.unwrap().status(), StatusCode::FORBIDDEN);

        let expired_token = "legacy-expired-token";
        let record = TaskTokenRecord {
            token_id: "tok_expired".into(),
            task_id: "task-expired".into(),
            purpose: "task".into(),
            models: vec!["mock-model".into()],
            budget_micros: 1_000_000,
            issued_at_ms: now_ms() - 2_000,
            expires_at_ms: now_ms() - 1,
            revoked_at_ms: None,
        };
        ledger
            .insert_task_token(&hash_token(expired_token), &record)
            .unwrap();
        assert_eq!(
            call(expired_token).await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );

        // require_task_tokens=true 时旧的无预算 token 也被拒绝。
        assert_eq!(
            call("unknown-legacy-token").await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        server.abort();
    }

    #[tokio::test]
    async fn chat_requires_bearer_token() {
        let ledger = UsageLedger::open_in_memory().unwrap();
        let state = GatewayState::new(GatewayConfig::default(), ledger).unwrap();
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .json(&json!({"messages": []}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        server.abort();
    }

    #[tokio::test]
    async fn proxy_forwards_json_and_records_usage() {
        let upstream = Router::new().route("/v1/chat/completions", post(upstream_json));
        let (upstream_addr, upstream_server) = serve_app(upstream).await;
        let ledger = UsageLedger::open_in_memory().unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                upstream_base_url: Some(format!("http://{upstream_addr}/v1")),
                upstream_api_key: Some("upstream-key".into()),
                ..GatewayConfig::default()
            },
            ledger.clone(),
        )
        .unwrap();
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .bearer_auth("run-proxy")
            .json(&json!({
                "model": "mock-model",
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let value: Value = response.json().await.unwrap();
        assert_eq!(value["choices"][0]["message"]["content"], "upstream reply");
        let totals = ledger.totals(&hash_token("run-proxy")).unwrap();
        assert_eq!(totals.calls, 1);
        assert_eq!(totals.prompt_tokens, 11);
        assert_eq!(totals.completion_tokens, 7);
        server.abort();
        upstream_server.abort();
    }

    #[tokio::test]
    async fn proxy_forwards_sse_and_records_usage() {
        let upstream = Router::new().route("/v1/chat/completions", post(upstream_sse));
        let (upstream_addr, upstream_server) = serve_app(upstream).await;
        let ledger = UsageLedger::open_in_memory().unwrap();
        let state = GatewayState::new(
            GatewayConfig {
                upstream_base_url: Some(format!("http://{upstream_addr}/v1")),
                ..GatewayConfig::default()
            },
            ledger.clone(),
        )
        .unwrap();
        let (address, server) = serve(state).await;
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let response = client
            .post(format!("http://{address}/v1/chat/completions"))
            .bearer_auth("run-sse")
            .json(&json!({
                "model": "mock-model",
                "stream": true,
                "messages": [{"role": "user", "content": "hello"}]
            }))
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success());
        let text = response.text().await.unwrap();
        assert!(text.contains("upstream sse"));
        assert!(text.contains("[DONE]"));
        let totals = ledger.totals(&hash_token("run-sse")).unwrap();
        assert_eq!(totals.calls, 1);
        assert_eq!(totals.prompt_tokens, 9);
        assert_eq!(totals.completion_tokens, 4);
        server.abort();
        upstream_server.abort();
    }
}
