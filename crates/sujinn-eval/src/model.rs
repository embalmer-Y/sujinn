//! 评测任务集和单次 run 的数据模型。

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sujinn_core::cost::{TaskOutcomeKind, TokenUsage};

/// 四臂：
/// A 无经验、B 经验记忆（冻结）、C 等预算多重试、D 选择性注入。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Arm {
    NoMemory,
    Experience,
    EqualBudgetRetry,
    SelectiveInjection,
}

impl Arm {
    pub const ALL: [Arm; 4] = [
        Arm::NoMemory,
        Arm::Experience,
        Arm::EqualBudgetRetry,
        Arm::SelectiveInjection,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Arm::NoMemory => "A",
            Arm::Experience => "B",
            Arm::EqualBudgetRetry => "C",
            Arm::SelectiveInjection => "D",
        }
    }
}

/// 主集与边界集分开报告。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskKind {
    #[default]
    Main,
    Boundary,
}

/// 一个真实任务。`acceptance` 是验收说明，验收脚本/夹具在后续接入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalTask {
    pub id: String,
    pub family: String,
    pub title: String,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub input_files: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub acceptance: String,
    pub budget_micros: u64,
    #[serde(default)]
    pub kind: TaskKind,
}

fn default_k() -> u32 {
    8
}

fn all_arms() -> Vec<Arm> {
    Arm::ALL.to_vec()
}

/// 评测集。v1 目标为 40 主任务 + 8 边界任务、K=8、四臂。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvalSuite {
    pub name: String,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default = "default_k")]
    pub k: u32,
    #[serde(default = "all_arms")]
    pub arms: Vec<Arm>,
    pub tasks: Vec<EvalTask>,
}

impl EvalSuite {
    pub fn from_json(text: &str) -> Result<Self> {
        let suite: Self = serde_json::from_str(text).context("parse eval suite JSON")?;
        suite.validate()?;
        Ok(suite)
    }

    pub fn from_path(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read eval suite {}", path.display()))?;
        Self::from_json(&text)
    }

    pub fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty() {
            bail!("suite name must not be empty");
        }
        if self.version.trim().is_empty() {
            bail!("suite version must not be empty");
        }
        if self.k == 0 {
            bail!("suite k must be greater than zero");
        }
        if self.arms.is_empty() {
            bail!("suite arms must not be empty");
        }
        let mut arms = HashSet::new();
        for arm in &self.arms {
            if !arms.insert(*arm) {
                bail!("duplicate arm {arm:?} in suite");
            }
        }
        if self.tasks.is_empty() {
            bail!("suite has no tasks");
        }
        let mut ids = HashSet::new();
        for task in &self.tasks {
            if task.id.trim().is_empty() {
                bail!("task id must not be empty");
            }
            if !ids.insert(task.id.as_str()) {
                bail!("duplicate task id {}", task.id);
            }
            if task.family.trim().is_empty() {
                bail!("task {} has an empty family", task.id);
            }
            if task.title.trim().is_empty() {
                bail!("task {} has an empty title", task.id);
            }
            if task.prompt.trim().is_empty() {
                bail!("task {} has an empty prompt", task.id);
            }
            if task.budget_micros == 0 {
                bail!("task {} has a zero budget", task.id);
            }
        }
        Ok(())
    }

    pub fn main_tasks(&self) -> impl Iterator<Item = &EvalTask> {
        self.tasks.iter().filter(|task| task.kind == TaskKind::Main)
    }

    pub fn boundary_tasks(&self) -> impl Iterator<Item = &EvalTask> {
        self.tasks
            .iter()
            .filter(|task| task.kind == TaskKind::Boundary)
    }

    /// 按完整 K 次、四臂重复计算的总运行次数。
    pub fn planned_runs(&self) -> u64 {
        self.tasks.len() as u64 * u64::from(self.k) * self.arms.len() as u64
    }
}

/// 单次 run 的结果。成本统一为 micros；`cost_micros` 是 product scope。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalRun {
    pub run_id: String,
    pub task_id: String,
    pub family: String,
    pub arm: Arm,
    pub repeat_index: u32,
    pub outcome: TaskOutcomeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_basis: Option<String>,
    pub cost_micros: u64,
    pub budget_micros: u64,
    #[serde(default)]
    pub tokens: TokenUsage,
    #[serde(default)]
    pub wall_ms: u64,
    #[serde(default)]
    pub human_min: f64,
    #[serde(default)]
    pub budget_exhausted: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_class: Option<String>,
}

impl EvalRun {
    pub fn accepted(&self) -> bool {
        self.outcome == TaskOutcomeKind::Accepted
    }

    pub fn within_budget(&self) -> bool {
        self.cost_micros <= self.budget_micros
    }

    pub fn success_at_budget(&self) -> bool {
        self.accepted() && self.within_budget()
    }
}

/// 读取 JSONL run 文件；空行忽略。
pub fn read_runs(path: impl AsRef<Path>) -> Result<Vec<EvalRun>> {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read eval runs {}", path.display()))?;
    let mut runs = Vec::new();
    for (line_index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let run: EvalRun = serde_json::from_str(line).with_context(|| {
            format!(
                "parse eval run at {} line {}",
                path.display(),
                line_index + 1
            )
        })?;
        runs.push(run);
    }
    Ok(runs)
}

/// 预留：按 K 计算总运行数，和 [EvalSuite::planned_runs] 同义。
pub fn planned_runs(suite: &EvalSuite) -> u64 {
    suite.planned_runs()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn suite() -> EvalSuite {
        EvalSuite {
            name: "unit".into(),
            version: "1".into(),
            description: None,
            k: 2,
            arms: Arm::ALL.to_vec(),
            tasks: vec![
                EvalTask {
                    id: "task-a".into(),
                    family: "file".into(),
                    title: "A".into(),
                    prompt: "do A".into(),
                    input_files: vec![],
                    acceptance: "A accepted".into(),
                    budget_micros: 100,
                    kind: TaskKind::Main,
                },
                EvalTask {
                    id: "task-b".into(),
                    family: "file".into(),
                    title: "B".into(),
                    prompt: "do B".into(),
                    input_files: vec![],
                    acceptance: "B accepted".into(),
                    budget_micros: 100,
                    kind: TaskKind::Boundary,
                },
            ],
        }
    }

    #[test]
    fn suite_validates_and_counts() {
        let suite = suite();
        suite.validate().unwrap();
        assert_eq!(suite.main_tasks().count(), 1);
        assert_eq!(suite.boundary_tasks().count(), 1);
        assert_eq!(suite.planned_runs(), 16);
    }

    #[test]
    fn duplicate_tasks_are_rejected() {
        let mut suite = suite();
        suite.tasks[1].id = "task-a".into();
        assert!(suite.validate().is_err());
    }

    #[test]
    fn default_arms_and_k_apply() {
        let value = serde_json::json!({
            "name": "defaults",
            "version": "1",
            "tasks": [{
                "id": "t",
                "family": "f",
                "title": "t",
                "prompt": "p",
                "budget_micros": 1
            }]
        });
        let suite: EvalSuite = serde_json::from_value(value).unwrap();
        suite.validate().unwrap();
        assert_eq!(suite.k, 8);
        assert_eq!(suite.arms, Arm::ALL.to_vec());
        assert_eq!(suite.planned_runs(), 32);
    }
}
