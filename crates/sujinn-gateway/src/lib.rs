//! sujinn 开发模型网关。
//!
//! R0 先提供 OpenAI Chat Completions 兼容入口：
//! - 无 upstream 时为确定性 mock，用于手机/DSH 离线联调；
//! - 有 upstream 时透传 Chat Completions（含 SSE）；
//! - 按 `Authorization: Bearer <token>` 归集用量，token 只存 SHA-256；
//!   `/v1/usage` 给汇总，`/v1/usage/calls` 给逐次调用（含请求开始时间）。
//!
//! 这是开发网关，不是生产云控制面：不签发/校验任务令牌、不做价格计费。

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::extract::State;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use uuid::Uuid;

pub mod ledger;

pub use ledger::{UsageCall, UsageLedger, UsageTotals};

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
    /// Mock 模式下的脚本化工具调用；第一次请求返回工具调用，看到 tool
    /// 结果后返回 `mock_reply`。仅用于开发/集成测试。
    pub mock_tool_call: Option<MockToolCall>,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            model: "sujinn-dev".into(),
            mock_reply: "sujinn dev gateway mock reply".into(),
            upstream_base_url: None,
            upstream_api_key: None,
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
}

pub fn router(state: GatewayState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/models", get(models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/usage", get(usage))
        .route("/v1/usage/calls", get(usage_calls))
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
    (
        status,
        Json(json!({
            "error": {
                "message": message,
                "type": "gateway_error"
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
