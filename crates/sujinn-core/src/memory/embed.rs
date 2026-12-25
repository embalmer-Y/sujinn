//! 嵌入提供者：OpenAI 兼容的 `/v1/embeddings` 和本机 Ollama。
//!
//! 查询侧指令前缀和提供者思路来自 KiroCrew
//! <https://github.com/kirodotdev/KiroCrew> @06b10fdac486116b50dc659533d8f291f7b12937，
//! `src/kiro_crew/embeddings_settings.py`（`SESSION_QUERY_INSTRUCTION`）和
//! `src/kiro_crew/embeddings_ollama.py`。Copyright Amazon.com, Inc. or its affiliates.
//! Licensed under the Apache License 2.0; see `licenses/kirocrew-LICENSE.txt`.
//!
//! Changes: translated to Rust and reduced to the HTTP providers; no in-process
//! llama.cpp, no FAISS, no priority queue. A failed call degrades to keyword search.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::{Db, settings};

/// 查询侧指令；按设计 §11 加到查询嵌入前面。设置成空或 `off` 可以关闭。
pub const DEFAULT_QUERY_INSTRUCTION: &str =
    "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery: ";
pub const DEFAULT_OLLAMA_URL: &str = "http://127.0.0.1:11434";
pub const DEFAULT_OLLAMA_MODEL: &str = "qwen3-embedding:0.6b";
/// 失败后多久内不再尝试嵌入，直接退回关键词检索。
const FAILURE_COOLDOWN: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

/// 一条查询向量，以及它是否带了查询指令（决定情景准入门槛）。
#[derive(Debug, Clone)]
pub struct QueryVector {
    pub vector: Vec<f32>,
    pub instructed: bool,
}

pub struct Embedder {
    client: reqwest::Client,
    warned_local: AtomicBool,
    last_failure: Mutex<Option<Instant>>,
}

impl Default for Embedder {
    fn default() -> Self {
        Self::new()
    }
}

impl Embedder {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            client,
            warned_local: AtomicBool::new(false),
            last_failure: Mutex::new(None),
        }
    }

    fn setting(db: &Db, key: &str) -> Option<String> {
        settings::get(db, key)
            .ok()
            .flatten()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
    }

    fn provider(db: &Db) -> String {
        Self::setting(db, "memory.embedding_provider").unwrap_or_else(|| "local".to_string())
    }

    fn query_instruction(db: &Db) -> Option<String> {
        match Self::setting(db, "memory.query_instruction") {
            Some(value)
                if value.eq_ignore_ascii_case("off") || value.eq_ignore_ascii_case("none") =>
            {
                None
            }
            Some(value) => Some(value),
            None => Some(DEFAULT_QUERY_INSTRUCTION.to_string()),
        }
    }

    fn in_cooldown(&self) -> bool {
        let guard = self
            .last_failure
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        matches!(*guard, Some(at) if at.elapsed() < FAILURE_COOLDOWN)
    }

    fn mark_failure(&self, provider: &str, error: impl std::fmt::Display) {
        let mut guard = self
            .last_failure
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let first = guard.is_none();
        *guard = Some(Instant::now());
        if first {
            tracing::warn!(
                "memory embedding via {provider} failed ({error}); falling back to keyword search"
            );
        } else {
            tracing::debug!("memory embedding via {provider} failed ({error})");
        }
    }

    fn clear_failure(&self) {
        *self
            .last_failure
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = None;
    }

    /// 写入侧的嵌入（不加查询指令）。
    pub async fn embed_document(&self, db: &Db, text: &str) -> Option<Vec<f32>> {
        if text.trim().is_empty() {
            return None;
        }
        let provider = Self::provider(db);
        if provider == "none" {
            return None;
        }
        if provider == "local" {
            if !self.warned_local.swap(true, Ordering::SeqCst) {
                tracing::warn!(
                    "memory.embedding_provider=local is not built into this binary (enable the embed-local feature); memory uses keyword search until an api or ollama provider is configured"
                );
            }
            return None;
        }
        if self.in_cooldown() {
            return None;
        }
        let result = match provider.as_str() {
            "api" => self.api_embed(db, text).await,
            "ollama" => self.ollama_embed(db, text).await,
            other => Err(anyhow_like(format!(
                "unknown memory.embedding_provider: {other}"
            ))),
        };
        match result {
            Ok(vector) => {
                self.clear_failure();
                Some(vector)
            }
            Err(error) => {
                self.mark_failure(&provider, &error);
                None
            }
        }
    }

    /// 查询侧的嵌入；按设置加查询指令。带指令时同时返回标志，用于选择准入门槛。
    pub async fn embed_query(&self, db: &Db, text: &str) -> Option<QueryVector> {
        let instruction = Self::query_instruction(db);
        let (input, instructed) = match instruction {
            Some(instruction) if !text.starts_with("Instruct:") => {
                (format!("{instruction}{text}"), true)
            }
            _ => (text.to_string(), false),
        };
        let vector = self.embed_document(db, &input).await?;
        Some(QueryVector { vector, instructed })
    }

    async fn api_embed(&self, db: &Db, text: &str) -> Result<Vec<f32>, String> {
        let url = Self::setting(db, "memory.embedding_api_url")
            .ok_or_else(|| "memory.embedding_api_url is not set".to_string())?;
        if !url.starts_with("http://") && !url.starts_with("https://") {
            return Err("memory.embedding_api_url must start with http:// or https://".to_string());
        }
        let model = Self::setting(db, "memory.embedding_api_model")
            .ok_or_else(|| "memory.embedding_api_model is not set".to_string())?;
        let key = std::env::var("SUJINN_MEMORY_EMBEDDING_API_KEY").ok();
        let mut request = self.client.post(&url).json(&json!({
            "model": model,
            "input": text,
        }));
        if let Some(key) = key.filter(|key| !key.is_empty()) {
            request = request.bearer_auth(key);
        }
        let response = request.send().await.map_err(|error| error.to_string())?;
        let status = response.status();
        let body: Value = response.json().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            return Err(format!(
                "status {status}: {}",
                body.get("error")
                    .and_then(|error| error.get("message").or(Some(error)))
                    .map(Value::to_string)
                    .unwrap_or_else(|| body.to_string())
            ));
        }
        let embedding = body
            .get("data")
            .and_then(Value::as_array)
            .and_then(|data| data.first())
            .and_then(|item| item.get("embedding"))
            .and_then(Value::as_array)
            .ok_or_else(|| "response has no data[0].embedding".to_string())?;
        parse_vector(embedding)
    }

    async fn ollama_embed(&self, db: &Db, text: &str) -> Result<Vec<f32>, String> {
        let base = Self::setting(db, "memory.ollama_url")
            .unwrap_or_else(|| DEFAULT_OLLAMA_URL.to_string());
        if !base.starts_with("http://") && !base.starts_with("https://") {
            return Err("memory.ollama_url must start with http:// or https://".to_string());
        }
        let model = Self::setting(db, "memory.ollama_model")
            .unwrap_or_else(|| DEFAULT_OLLAMA_MODEL.to_string());
        let url = format!("{}/api/embed", base.trim_end_matches('/'));
        let response = self
            .client
            .post(&url)
            .json(&json!({ "model": model, "input": text }))
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let status = response.status();
        let body: Value = response.json().await.map_err(|error| error.to_string())?;
        if !status.is_success() {
            return Err(format!(
                "status {status}: {}",
                body.get("error")
                    .map(Value::to_string)
                    .unwrap_or_else(|| body.to_string())
            ));
        }
        let embedding = body
            .get("embeddings")
            .and_then(Value::as_array)
            .and_then(|embeddings| embeddings.first())
            .and_then(Value::as_array)
            .ok_or_else(|| "response has no embeddings[0]".to_string())?;
        parse_vector(embedding)
    }
}

fn parse_vector(values: &[Value]) -> Result<Vec<f32>, String> {
    if values.is_empty() {
        return Err("embedding is empty".to_string());
    }
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        let number = value
            .as_f64()
            .ok_or_else(|| "embedding contains a non-number".to_string())?;
        if !number.is_finite() {
            return Err("embedding contains a non-finite number".to_string());
        }
        out.push(number as f32);
    }
    if out.len() > 16_384 {
        return Err("embedding is unreasonably large".to_string());
    }
    Ok(out)
}

/// 小范围的内部错误展示类型，避免把 anyhow 拉进 core。
struct EmbedError(String);

impl std::fmt::Display for EmbedError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

fn anyhow_like(message: impl Into<String>) -> String {
    EmbedError(message.into()).0
}
