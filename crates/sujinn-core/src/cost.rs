//! 成本账本的基础类型与事件 schema。
//!
//! 口径见 `docs/eval-standard-v1.md`：
//! - 五个互斥 token 桶，`total` 必须等于五者之和；
//! - 金额为整数 micros（1 元 = 1,000,000 micros）；
//! - 每次计费调用写 `usage.recorded`，任务终态写 `task.outcome`。
//!
//! DSH ACP 的 `used/size` 是上下文占用，不是这里的总 token。真实成本应来自
//! 模型网关按任务令牌记录的分项用量；评测/开发环境可用同一个 schema。

use serde::{Deserialize, Serialize};
use sujinn_proto::Event;

use crate::{CoreError, EventLog, Result};

/// 当前事件 schema 版本。
pub const SCHEMA_VERSION: u32 = 1;

fn require_non_empty(value: &str, field: &str) -> Result<()> {
    if value.trim().is_empty() {
        return Err(CoreError::Invalid(format!("{field} must not be empty")));
    }
    Ok(())
}

/// 五个互斥 token 桶及合计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenUsage {
    #[serde(default)]
    pub input_uncached: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    #[serde(default)]
    pub output_text: u64,
    #[serde(default)]
    pub reasoning: u64,
    #[serde(default)]
    pub total: u64,
}

impl TokenUsage {
    /// 由五个桶构造，自动计算 `total`。
    pub fn new(
        input_uncached: u64,
        cache_read: u64,
        cache_write: u64,
        output_text: u64,
        reasoning: u64,
    ) -> Self {
        let total = [
            input_uncached,
            cache_read,
            cache_write,
            output_text,
            reasoning,
        ]
        .into_iter()
        .fold(0u64, u64::saturating_add);
        Self {
            input_uncached,
            cache_read,
            cache_write,
            output_text,
            reasoning,
            total,
        }
    }

    /// 五桶之和；溢出返回 `None`。
    pub fn bucket_sum(&self) -> Option<u64> {
        [
            self.input_uncached,
            self.cache_read,
            self.cache_write,
            self.output_text,
            self.reasoning,
        ]
        .into_iter()
        .try_fold(0u64, u64::checked_add)
    }

    /// 校验 `total` 与五桶一致。
    pub fn validate(&self) -> Result<()> {
        let sum = self
            .bucket_sum()
            .ok_or_else(|| CoreError::Invalid("token usage bucket sum overflows u64".into()))?;
        if sum != self.total {
            return Err(CoreError::Invalid(format!(
                "token usage total {} does not match bucket sum {sum}",
                self.total
            )));
        }
        Ok(())
    }
}

/// 一次模型调用的价格卡。费率单位是 micros / 1M tokens。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelPrice {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    pub input_uncached_micros_per_million_tokens: u64,
    pub cache_read_micros_per_million_tokens: u64,
    pub cache_write_micros_per_million_tokens: u64,
    pub output_micros_per_million_tokens: u64,
    pub reasoning_micros_per_million_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_of_day: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// 一张带版本的价格表。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceTable {
    pub id: String,
    pub currency: String,
    pub effective_from: String,
    pub models: Vec<ModelPrice>,
}

impl PriceTable {
    /// 按 provider/model 查价格；当前 R0 只取第一条匹配。
    pub fn price_for(&self, provider: &str, model: &str) -> Result<&ModelPrice> {
        self.models
            .iter()
            .find(|price| price.provider == provider && price.model == model)
            .ok_or_else(|| {
                CoreError::NotFound(format!(
                    "no price for {provider}/{model} in price table {}",
                    self.id
                ))
            })
    }

    /// 用本地价格表计算一次 token 成本。每个分项单独向上取整到 micros。
    pub fn cost(&self, provider: &str, model: &str, usage: TokenUsage) -> Result<UsageCost> {
        usage.validate()?;
        let price = self.price_for(provider, model)?;
        let components = CostComponents {
            input_uncached: charge(
                usage.input_uncached,
                price.input_uncached_micros_per_million_tokens,
            )?,
            cache_read: charge(usage.cache_read, price.cache_read_micros_per_million_tokens)?,
            cache_write: charge(
                usage.cache_write,
                price.cache_write_micros_per_million_tokens,
            )?,
            output: charge(usage.output_text, price.output_micros_per_million_tokens)?,
            reasoning: charge(usage.reasoning, price.reasoning_micros_per_million_tokens)?,
            tool: 0,
            other: 0,
        };
        let amount_micros = components
            .total()
            .ok_or_else(|| CoreError::Invalid("cost component sum overflows u64".into()))?;
        Ok(UsageCost {
            currency: self.currency.clone(),
            amount_micros,
            source: CostSource::Local,
            price_table: self.id.clone(),
            components,
        })
    }
}

/// 费率是 micros / 1M tokens；结果向上取整，避免少报。
fn charge(tokens: u64, micros_per_million_tokens: u64) -> Result<u64> {
    let numerator = u128::from(tokens)
        .checked_mul(u128::from(micros_per_million_tokens))
        .ok_or_else(|| CoreError::Invalid("token cost multiplication overflows u128".into()))?;
    let micros = numerator.div_ceil(1_000_000);
    u64::try_from(micros).map_err(|_| CoreError::Invalid("token cost overflows u64 micros".into()))
}

/// 成本分项；字段与事件中的 `cost.components` 对应。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CostComponents {
    #[serde(default)]
    pub input_uncached: u64,
    #[serde(default)]
    pub cache_read: u64,
    #[serde(default)]
    pub cache_write: u64,
    #[serde(default)]
    pub output: u64,
    #[serde(default)]
    pub reasoning: u64,
    #[serde(default)]
    pub tool: u64,
    #[serde(default)]
    pub other: u64,
}

impl CostComponents {
    pub fn total(&self) -> Option<u64> {
        [
            self.input_uncached,
            self.cache_read,
            self.cache_write,
            self.output,
            self.reasoning,
            self.tool,
            self.other,
        ]
        .into_iter()
        .try_fold(0u64, u64::checked_add)
    }
}

/// 一次调用的成本。`amount_micros` 必须等于分项之和。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCost {
    pub currency: String,
    pub amount_micros: u64,
    pub source: CostSource,
    pub price_table: String,
    pub components: CostComponents,
}

impl UsageCost {
    pub fn validate(&self) -> Result<()> {
        require_non_empty(&self.currency, "cost.currency")?;
        require_non_empty(&self.price_table, "cost.price_table")?;
        let total = self
            .components
            .total()
            .ok_or_else(|| CoreError::Invalid("cost components overflow u64".into()))?;
        if total != self.amount_micros {
            return Err(CoreError::Invalid(format!(
                "cost amount {} does not match component sum {total}",
                self.amount_micros
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostSource {
    Provider,
    Local,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostScope {
    Product,
    MemoryBuild,
    Eval,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageKind {
    Llm,
    Embedding,
    Tool,
    Image,
    Audio,
    Judge,
    Memory,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Plan,
    Act,
    Verify,
    Retrieve,
    Extract,
    Consolidate,
    Judge,
    Memory,
    Other,
}

/// 一次计费调用的 `usage.recorded` 事件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageRecorded {
    pub schema_version: u32,
    pub kind: UsageKind,
    pub scope: CostScope,
    pub call_id: String,
    pub attempt_id: String,
    pub trace_id: String,
    pub span_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_span_id: Option<String>,
    pub purpose: Purpose,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_request_id: Option<String>,
    pub usage: TokenUsage,
    pub usage_split_known: bool,
    pub cost: UsageCost,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_class: Option<String>,
    pub retry_index: u32,
    pub latency_ms: u64,
    pub started_at: i64,
    pub ended_at: i64,
}

impl UsageRecorded {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(CoreError::Invalid(format!(
                "unsupported usage.recorded schema version {}",
                self.schema_version
            )));
        }
        require_non_empty(&self.call_id, "call_id")?;
        require_non_empty(&self.attempt_id, "attempt_id")?;
        require_non_empty(&self.provider, "provider")?;
        require_non_empty(&self.model, "model")?;
        require_non_empty(&self.status, "status")?;
        self.usage.validate()?;
        self.cost.validate()?;
        Ok(())
    }
}

/// `task.outcome` 的 outcome 取值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskOutcomeKind {
    Accepted,
    Failed,
    Cancelled,
    BudgetExhausted,
    Interrupted,
}

/// 三个 scope 的任务成本合计。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeCosts {
    #[serde(default)]
    pub product: u64,
    #[serde(default)]
    pub memory_build: u64,
    #[serde(default)]
    pub eval: u64,
}

/// 任务终态的 `task.outcome` 事件；成功只由独立验收产生。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskOutcome {
    pub schema_version: u32,
    pub task_id: String,
    pub outcome: TaskOutcomeKind,
    pub success: bool,
    pub success_basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_at: Option<i64>,
    pub completed_at: i64,
    pub attempts: u32,
    pub subtasks: u32,
    pub tokens: TokenUsage,
    pub cost_micros: ScopeCosts,
    pub cost_currency: String,
    pub budget_exhausted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<String>,
    pub human_min: f64,
    pub wall_ms: u64,
}

impl TaskOutcome {
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(CoreError::Invalid(format!(
                "unsupported task.outcome schema version {}",
                self.schema_version
            )));
        }
        require_non_empty(&self.task_id, "task_id")?;
        require_non_empty(&self.success_basis, "success_basis")?;
        require_non_empty(&self.cost_currency, "cost_currency")?;
        self.tokens.validate()?;
        if self.success != matches!(self.outcome, TaskOutcomeKind::Accepted) {
            return Err(CoreError::Invalid(
                "task.outcome success must equal (outcome == accepted)".into(),
            ));
        }
        if self.success && self.accepted_at.is_none() {
            return Err(CoreError::Invalid(
                "accepted task.outcome must include accepted_at".into(),
            ));
        }
        if !self.human_min.is_finite() || self.human_min < 0.0 {
            return Err(CoreError::Invalid(
                "human_min must be a finite non-negative number".into(),
            ));
        }
        Ok(())
    }
}

/// 写入 `usage.recorded`。事件外层的 `task_id` 用于任务级归集。
pub fn record_usage(events: &EventLog, task_id: &str, usage: &UsageRecorded) -> Result<Event> {
    require_non_empty(task_id, "task_id")?;
    usage.validate()?;
    events.append_full(
        "usage.recorded",
        Some(task_id),
        None,
        serde_json::to_value(usage)?,
    )
}

/// 写入 `task.outcome`。调用方负责“只写一次”；幂等由引擎/评测 runner 保证。
pub fn record_outcome(events: &EventLog, outcome: &TaskOutcome) -> Result<Event> {
    outcome.validate()?;
    events.append_full(
        "task.outcome",
        Some(&outcome.task_id),
        None,
        serde_json::to_value(outcome)?,
    )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::Db;

    fn price_table() -> PriceTable {
        PriceTable {
            id: "test-prices-1".into(),
            currency: "CNY".into(),
            effective_from: "2026-12-28".into(),
            models: vec![ModelPrice {
                provider: "test".into(),
                model: "test-model".into(),
                model_version: Some("v1".into()),
                input_uncached_micros_per_million_tokens: 1_000_000,
                cache_read_micros_per_million_tokens: 100_000,
                cache_write_micros_per_million_tokens: 2_000_000,
                output_micros_per_million_tokens: 3_000_000,
                reasoning_micros_per_million_tokens: 4_000_000,
                time_of_day: None,
                service_tier: None,
                notes: None,
            }],
        }
    }

    fn usage_event(table: &PriceTable) -> UsageRecorded {
        let usage = TokenUsage::new(1_000_000, 2_000_000, 500_000, 100_000, 50_000);
        UsageRecorded {
            schema_version: SCHEMA_VERSION,
            kind: UsageKind::Llm,
            scope: CostScope::Product,
            call_id: "call-1".into(),
            attempt_id: "attempt-1".into(),
            trace_id: "task-1:attempt-1".into(),
            span_id: "span-1".into(),
            parent_span_id: None,
            purpose: Purpose::Act,
            provider: "test".into(),
            model: "test-model".into(),
            model_version: Some("v1".into()),
            provider_request_id: None,
            usage,
            usage_split_known: true,
            cost: table.cost("test", "test-model", usage).unwrap(),
            status: "ok".into(),
            error_class: None,
            retry_index: 0,
            latency_ms: 100,
            started_at: 1_000,
            ended_at: 1_100,
        }
    }

    #[test]
    fn token_usage_total_must_match_buckets() {
        let usage = TokenUsage::new(1, 2, 3, 4, 5);
        assert_eq!(usage.total, 15);
        usage.validate().unwrap();

        let mismatch = TokenUsage { total: 14, ..usage };
        assert!(mismatch.validate().is_err());
    }

    #[test]
    fn price_cost_uses_integer_micros_and_rounds_up() {
        let table = price_table();
        let usage = TokenUsage::new(1, 0, 0, 0, 0);
        let cost = table.cost("test", "test-model", usage).unwrap();

        // 1 token * 1,000,000 micros / 1,000,000 tokens = 1 micro.
        assert_eq!(cost.components.input_uncached, 1);
        assert_eq!(cost.amount_micros, 1);
        assert_eq!(cost.price_table, "test-prices-1");
        assert_eq!(cost.currency, "CNY");
        cost.validate().unwrap();
    }

    #[test]
    fn missing_price_model_is_not_found() {
        let table = price_table();
        let error = table
            .price_for("nope", "test-model")
            .expect_err("missing price should fail");
        assert!(matches!(error, CoreError::NotFound(_)));
    }

    #[test]
    fn usage_event_records_buckets_and_cost() {
        let table = price_table();
        let event = usage_event(&table);
        event.validate().unwrap();

        let value = serde_json::to_value(&event).unwrap();
        assert_eq!(value["usage"]["total"], 3_650_000);
        assert_eq!(value["cost"]["price_table"], "test-prices-1");
        assert_eq!(value["cost"]["amount_micros"], 2_700_000);

        let roundtrip: UsageRecorded = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, event);
    }

    #[test]
    fn task_outcome_requires_matching_success_and_acceptance() {
        let mut outcome = TaskOutcome {
            schema_version: SCHEMA_VERSION,
            task_id: "task-1".into(),
            outcome: TaskOutcomeKind::Accepted,
            success: true,
            success_basis: "acceptance_script_passed".into(),
            accepted_at: Some(2_000),
            completed_at: 2_100,
            attempts: 1,
            subtasks: 1,
            tokens: TokenUsage::new(10, 0, 0, 5, 0),
            cost_micros: ScopeCosts::default(),
            cost_currency: "CNY".into(),
            budget_exhausted: false,
            failure_class: None,
            human_min: 0.0,
            wall_ms: 100,
        };
        outcome.validate().unwrap();

        outcome.success = false;
        assert!(outcome.validate().is_err());

        outcome.success = true;
        outcome.accepted_at = None;
        assert!(outcome.validate().is_err());
    }

    #[test]
    fn record_usage_and_outcome_append_events() {
        let db = Arc::new(Db::open_in_memory().unwrap());
        let events = EventLog::new(db);
        let table = price_table();
        let usage = usage_event(&table);
        let appended = record_usage(&events, "task-1", &usage).unwrap();
        assert_eq!(appended.k, "usage.recorded");
        assert_eq!(appended.task_id.as_deref(), Some("task-1"));

        let outcome = TaskOutcome {
            schema_version: SCHEMA_VERSION,
            task_id: "task-1".into(),
            outcome: TaskOutcomeKind::Accepted,
            success: true,
            success_basis: "acceptance_script_passed".into(),
            accepted_at: Some(2_000),
            completed_at: 2_100,
            attempts: 1,
            subtasks: 1,
            tokens: TokenUsage::new(10, 0, 0, 5, 0),
            cost_micros: ScopeCosts {
                product: 2_700_000,
                ..ScopeCosts::default()
            },
            cost_currency: "CNY".into(),
            budget_exhausted: false,
            failure_class: None,
            human_min: 0.0,
            wall_ms: 100,
        };
        let appended = record_outcome(&events, &outcome).unwrap();
        assert_eq!(appended.k, "task.outcome");
        assert_eq!(appended.task_id.as_deref(), Some("task-1"));

        let events = events.since(0, events.last_id().unwrap(), 10).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].d["usage"]["total"], 3_650_000);
        assert_eq!(events[1].d["outcome"], "accepted");
    }
}
