//! 任务集 × 四臂 × K 次的调度骨架。
//!
//! 具体 Agent 由 [EvalBackend] 提供；R0 后续接入 DSH ACP + 开发模型网关。
//! 当前执行顺序固定为 task → arm → repeat，便于复现；执行顺序效应的控制
//! 在后续评测协议中另行处理。

use anyhow::{Context, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use sujinn_core::cost::{CostComponents, TaskOutcomeKind, TokenUsage};

use crate::{Arm, EvalRun, EvalSuite, EvalTask};

/// 一次 run 的输入。
#[derive(Debug, Clone)]
pub struct RunRequest {
    pub run_id: String,
    pub task: EvalTask,
    pub arm: Arm,
    pub repeat_index: u32,
}

/// 后端返回的单次 run 结果；任务/臂/预算由 runner 填充。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunOutput {
    pub outcome: TaskOutcomeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_basis: Option<String>,
    pub cost_micros: u64,
    /// 固定基础价场景成本；价格表没有基础价行时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_cost_micros: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_cost_components: Option<CostComponents>,
    #[serde(default)]
    pub tokens: TokenUsage,
    #[serde(default)]
    pub cost_components: CostComponents,
    #[serde(default)]
    pub wall_ms: u64,
    #[serde(default)]
    pub human_min: f64,
    #[serde(default)]
    pub budget_exhausted: bool,
    #[serde(default)]
    pub attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<String>,
}

/// 评测执行后端。真实实现将驱动 DSH（或未来的可选 CLI 服务），测试用 stub。
#[async_trait]
pub trait EvalBackend: Send + Sync {
    async fn run(&self, request: RunRequest) -> Result<RunOutput>;
}

/// 按完整矩阵执行评测。
pub struct EvalRunner<B> {
    backend: B,
}

impl<B: EvalBackend> EvalRunner<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    pub fn plan(suite: &EvalSuite) -> Vec<RunRequest> {
        let mut requests = Vec::new();
        for task in &suite.tasks {
            for arm in &suite.arms {
                for repeat_index in 0..suite.k {
                    let run_id = format!(
                        "{}@{}:{}:{}:{}",
                        suite.name,
                        suite.version,
                        task.id,
                        arm.label(),
                        repeat_index
                    );
                    requests.push(RunRequest {
                        run_id,
                        task: task.clone(),
                        arm: *arm,
                        repeat_index,
                    });
                }
            }
        }
        requests
    }

    pub async fn run_suite(&self, suite: &EvalSuite) -> Result<Vec<EvalRun>> {
        suite.validate()?;
        let requests = Self::plan(suite);
        let mut runs = Vec::with_capacity(requests.len());
        for request in requests {
            runs.push(self.run_one(request).await?);
        }
        Ok(runs)
    }

    /// 执行一次 run；供 CLI 流式落盘和 `run_suite` 复用。
    pub async fn run_one(&self, request: RunRequest) -> Result<EvalRun> {
        let run_id = request.run_id.clone();
        let task_id = request.task.id.clone();
        let family = request.task.family.clone();
        let arm = request.arm;
        let repeat_index = request.repeat_index;
        let budget_micros = request.task.budget_micros;
        let token_budget = request.task.budget_tokens;
        let base_budget_micros = request.task.base_budget_micros;
        let task_token_budget = token_budget;
        let output = self
            .backend
            .run(request)
            .await
            .with_context(|| format!("backend failed for run {run_id}"))?;
        let token_budget_exhausted = task_token_budget.is_some_and(|budget| {
            output.outcome != TaskOutcomeKind::Accepted && output.tokens.total >= budget
        });
        Ok(EvalRun {
            run_id,
            task_id,
            family,
            arm,
            repeat_index,
            outcome: output.outcome,
            success_basis: output.success_basis,
            cost_micros: output.cost_micros,
            budget_micros,
            token_budget,
            base_budget_micros,
            base_cost_micros: output.base_cost_micros,
            base_cost_components: output.base_cost_components,
            tokens: output.tokens,
            cost_components: output.cost_components,
            wall_ms: output.wall_ms,
            human_min: output.human_min,
            budget_exhausted: output.budget_exhausted,
            token_budget_exhausted,
            attempts: output.attempts,
            failure_class: output.failure_class,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use serde_json::json;

    struct RecordingBackend {
        requests: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl EvalBackend for RecordingBackend {
        async fn run(&self, request: RunRequest) -> Result<RunOutput> {
            self.requests.lock().unwrap().push(request.run_id.clone());
            let accepted = request.arm != Arm::Experience;
            Ok(RunOutput {
                outcome: if accepted {
                    TaskOutcomeKind::Accepted
                } else {
                    TaskOutcomeKind::Failed
                },
                success_basis: accepted.then(|| "test".into()),
                cost_micros: 100,
                base_cost_micros: None,
                base_cost_components: None,
                tokens: TokenUsage::new(10, 0, 0, 1, 0),
                cost_components: CostComponents::default(),
                wall_ms: 5,
                human_min: 0.0,
                budget_exhausted: false,
                attempts: 1,
                failure_class: (!accepted).then(|| "test_failed".into()),
            })
        }
    }

    fn suite() -> EvalSuite {
        serde_json::from_value(json!({
            "name": "runner",
            "version": "1",
            "k": 2,
            "arms": ["no_memory", "experience"],
            "tasks": [{
                "id": "task-1",
                "family": "file",
                "title": "runner task",
                "prompt": "do it",
                "budget_micros": 500,
                "budget_tokens": 1000,
                "base_budget_micros": 400
            }]
        }))
        .unwrap()
    }

    #[test]
    fn plan_covers_every_combination_in_order() {
        let plan = EvalRunner::<RecordingBackend>::plan(&suite());
        assert_eq!(plan.len(), 4);
        assert_eq!(plan[0].run_id, "runner@1:task-1:A:0");
        assert_eq!(plan[1].repeat_index, 1);
        assert_eq!(plan[2].arm, Arm::Experience);
    }

    #[tokio::test]
    async fn runner_records_results_and_budget() {
        let backend = RecordingBackend {
            requests: Mutex::new(Vec::new()),
        };
        let runner = EvalRunner::new(backend);
        let runs = runner.run_suite(&suite()).await.unwrap();
        assert_eq!(runs.len(), 4);
        assert_eq!(runs[0].budget_micros, 500);
        assert_eq!(runs[0].token_budget, Some(1000));
        assert_eq!(runs[0].base_budget_micros, Some(400));
        assert_eq!(runs[0].task_id, "task-1");
        assert_eq!(runs[0].outcome, TaskOutcomeKind::Accepted);
        assert_eq!(runs[2].outcome, TaskOutcomeKind::Failed);
        assert_eq!(runs[2].failure_class.as_deref(), Some("test_failed"));
    }
}
