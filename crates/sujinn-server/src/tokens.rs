//! Local task-token broker for the R1 engine spike.
//!
//! When a gateway admin token is configured, every DSH worker attempt gets a
//! short-lived gateway task token with the remaining task token budget. The
//! gateway enforces the budget; the broker settles gateway usage back into
//! `attempts.tokens` and revokes the attempt token.
//!
//! Production replaces this with the App token proxy + cloud control plane.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

#[derive(Debug, Clone)]
pub struct TokenBroker {
    base_url: String,
    admin_token: String,
    model: String,
    task_budget_default: u64,
    lead_budget_default: u64,
    ttl_seconds: u64,
    client: reqwest::Client,
}

#[derive(Debug, Clone)]
pub struct MintedToken {
    pub token: String,
    pub token_id: String,
    pub budget_tokens: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct TokenStatus {
    pub spent_tokens: u64,
    pub remaining_tokens: u64,
    pub valid: bool,
}

#[derive(Debug, Deserialize)]
struct MintResponse {
    token: String,
    token_id: String,
    budget_tokens: u64,
}

#[derive(Debug, Deserialize)]
struct StatusResponse {
    spent_tokens: u64,
    remaining_tokens: u64,
    valid: bool,
}

impl TokenBroker {
    /// Enabled only when `SUJINN_GATEWAY_ADMIN_TOKEN` and
    /// `SUJINN_GATEWAY_BASE_URL` are both set.
    pub fn from_env() -> Option<Self> {
        let admin_token = std::env::var("SUJINN_GATEWAY_ADMIN_TOKEN")
            .ok()
            .filter(|value| !value.trim().is_empty())?;
        let base_url = std::env::var("SUJINN_GATEWAY_BASE_URL")
            .ok()
            .filter(|value| !value.trim().is_empty())?;
        let model = std::env::var("SUJINN_GATEWAY_MODEL")
            .or_else(|_| std::env::var("SUJINN_DSH_GATEWAY_MODEL"))
            .unwrap_or_else(|_| "sujinn-dev".to_string());
        let task_budget_default = std::env::var("SUJINN_TASK_BUDGET_TOKENS")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|value| *value > 0)
            .unwrap_or(40_305);
        let lead_budget_default = std::env::var("SUJINN_LEAD_BUDGET_TOKENS")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|value| *value > 0)
            .unwrap_or(1_000_000);
        let ttl_seconds = std::env::var("SUJINN_TASK_TOKEN_TTL_SECONDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(600);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
            .ok()?;
        Some(Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            admin_token,
            model,
            task_budget_default,
            lead_budget_default,
            ttl_seconds,
            client,
        })
    }

    pub fn task_budget_default(&self) -> u64 {
        self.task_budget_default
    }

    pub async fn mint_lead(&self) -> Result<MintedToken> {
        self.mint("lead", "lead", self.lead_budget_default).await
    }

    pub async fn mint(
        &self,
        task_id: &str,
        purpose: &str,
        budget_tokens: u64,
    ) -> Result<MintedToken> {
        if budget_tokens == 0 {
            bail!("task token budget is zero");
        }
        let body = serde_json::json!({
            "task_id": task_id,
            "purpose": purpose,
            "models": [self.model],
            "budget_tokens": budget_tokens,
            "ttl_seconds": self.ttl_seconds,
        });
        let response = self
            .client
            .post(format!("{}/v1/task-tokens", self.base_url))
            .header("X-Sujinn-Admin", &self.admin_token)
            .json(&body)
            .send()
            .await
            .context("minting task token")?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!("gateway rejected task token ({status}): {text}");
        }
        let minted: MintResponse = response.json().await.context("decoding task token")?;
        Ok(MintedToken {
            token: minted.token,
            token_id: minted.token_id,
            budget_tokens: minted.budget_tokens,
        })
    }

    pub async fn status(&self, token: &str) -> Result<TokenStatus> {
        let response = self
            .client
            .get(format!("{}/v1/task-tokens/current", self.base_url))
            .bearer_auth(token)
            .send()
            .await
            .context("reading task token status")?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!("gateway rejected task token status ({status}): {text}");
        }
        let value: StatusResponse = response
            .json()
            .await
            .context("decoding task token status")?;
        Ok(TokenStatus {
            spent_tokens: value.spent_tokens,
            remaining_tokens: value.remaining_tokens,
            valid: value.valid,
        })
    }

    pub async fn revoke(&self, token_id: &str) -> Result<()> {
        let response = self
            .client
            .delete(format!("{}/v1/task-tokens/{token_id}", self.base_url))
            .header("X-Sujinn-Admin", &self.admin_token)
            .send()
            .await
            .context("revoking task token")?;
        let status = response.status();
        if !status.is_success() {
            let text = response.text().await.unwrap_or_default();
            bail!("gateway rejected task token revoke ({status}): {text}");
        }
        Ok(())
    }
}
