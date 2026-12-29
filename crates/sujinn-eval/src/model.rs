//! 评测任务集和单次 run 的数据模型。

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sujinn_core::cost::{CostComponents, TaskOutcomeKind, TokenUsage};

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

/// 一个真实任务。`acceptance` 是验收说明；`acceptance_script` + params
/// 给独立验收器，`fixture_dir` 指向需要复制进任务工作区的夹具目录。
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixture_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance_script: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub acceptance_params: Value,
    /// 实际时段价场景的任务预算（产品口径）。
    pub budget_micros: u64,
    /// 总 token 预算（primary budget）：`tokens.total`，含缓存读和推理 token。
    /// Suite 要么全部任务都声明，要么全部不声明；声明后 C 臂按 token 预算
    /// 停止重试，报告给 `success_at_token_budget`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<u64>,
    /// 固定基础价场景的任务预算。Suite 要么全部任务都声明，要么全部不声明；
    /// 未声明时旧报告沿用 `budget_micros`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_budget_micros: Option<u64>,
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
        let with_base_budget = self
            .tasks
            .iter()
            .filter(|task| task.base_budget_micros.is_some())
            .count();
        if with_base_budget != 0 && with_base_budget != self.tasks.len() {
            bail!("suite must set base_budget_micros for all tasks or for none");
        }
        let with_token_budget = self
            .tasks
            .iter()
            .filter(|task| task.budget_tokens.is_some())
            .count();
        if with_token_budget != 0 && with_token_budget != self.tasks.len() {
            bail!("suite must set budget_tokens for all tasks or for none");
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
            if task.base_budget_micros == Some(0) {
                bail!("task {} has a zero base budget", task.id);
            }
            if task.budget_tokens == Some(0) {
                bail!("task {} has a zero token budget", task.id);
            }
            if task
                .fixture_dir
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                bail!("task {} has an empty fixture_dir", task.id);
            }
            if task
                .acceptance_script
                .as_deref()
                .is_some_and(|value| value.trim().is_empty())
            {
                bail!("task {} has an empty acceptance_script", task.id);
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
    /// 总 token 预算；旧 run 没有该字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget: Option<u64>,
    /// 固定基础价场景预算；旧 run 没有该字段。缺失时固定的基础价报告
    /// 沿用 `budget_micros`，保持旧报告可复现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_budget_micros: Option<u64>,
    /// 固定基础价场景下的模型成本（不带时段）；旧 run 没有该字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_cost_micros: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_cost_components: Option<CostComponents>,
    #[serde(default)]
    pub tokens: TokenUsage,
    /// 模型成本分项（micros）；工具/记忆/评测等由其他 scope 另行归集。
    #[serde(default)]
    pub cost_components: CostComponents,
    #[serde(default)]
    pub wall_ms: u64,
    #[serde(default)]
    pub human_min: f64,
    #[serde(default)]
    pub budget_exhausted: bool,
    /// 未验收且 token 总量达到 token 预算；旧 run 没有该字段。
    #[serde(default)]
    pub token_budget_exhausted: bool,
    /// 本次 run 实际执行的 worker 会话数；A/B/D 为 1，C 至多 4。
    #[serde(default)]
    pub attempts: u32,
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

    /// 总 token 预算下的成功；未声明 token 预算时为 None。
    pub fn within_token_budget(&self) -> Option<bool> {
        self.token_budget.map(|budget| self.tokens.total <= budget)
    }

    pub fn success_at_token_budget(&self) -> Option<bool> {
        self.token_budget
            .map(|budget| self.accepted() && self.tokens.total <= budget)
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
                    fixture_dir: None,
                    acceptance_script: None,
                    acceptance_params: Value::Null,
                    budget_micros: 100,
                    budget_tokens: None,
                    base_budget_micros: None,
                    kind: TaskKind::Main,
                },
                EvalTask {
                    id: "task-b".into(),
                    family: "file".into(),
                    title: "B".into(),
                    prompt: "do B".into(),
                    input_files: vec![],
                    acceptance: "B accepted".into(),
                    fixture_dir: None,
                    acceptance_script: None,
                    acceptance_params: Value::Null,
                    budget_micros: 100,
                    budget_tokens: None,
                    base_budget_micros: None,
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
    fn base_budgets_must_be_declared_for_all_tasks_or_none() {
        let mut suite = suite();
        suite.tasks[0].base_budget_micros = Some(80);
        assert!(suite.validate().is_err());
        suite.tasks[1].base_budget_micros = Some(80);
        suite.validate().unwrap();
        suite.tasks[1].base_budget_micros = Some(0);
        assert!(suite.validate().is_err());
    }

    #[test]
    fn token_budgets_must_be_declared_for_all_tasks_or_none() {
        let mut suite = suite();
        suite.tasks[0].budget_tokens = Some(1_000);
        assert!(suite.validate().is_err());
        suite.tasks[1].budget_tokens = Some(1_000);
        suite.validate().unwrap();
        suite.tasks[1].budget_tokens = Some(0);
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

    #[test]
    fn r0_main_suite_has_forty_plus_eight_tasks() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/suites/r0-main.json");
        let suite = EvalSuite::from_path(path).unwrap();
        assert_eq!(suite.k, 8);
        assert_eq!(suite.arms, Arm::ALL.to_vec());
        assert_eq!(suite.main_tasks().count(), 40);
        assert_eq!(suite.boundary_tasks().count(), 8);
        assert_eq!(suite.planned_runs(), 1536);
        let mut families = std::collections::BTreeMap::new();
        for task in suite.main_tasks() {
            *families.entry(task.family.clone()).or_insert(0) += 1;
            assert!(task.fixture_dir.is_some(), "{} lacks fixtures", task.id);
            assert!(
                task.acceptance_script.is_some(),
                "{} lacks acceptance script",
                task.id
            );
        }
        assert_eq!(families.len(), 5);
        assert!(families.values().all(|count| *count == 8), "{families:?}");
    }

    #[test]
    fn r01_candidate_declares_both_budgets_and_audit_fixes() {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/suites/r0.1-candidate.json");
        let suite = EvalSuite::from_path(path).unwrap();
        assert_eq!(suite.k, 8);
        assert_eq!(suite.tasks.len(), 48);
        assert_eq!(suite.planned_runs(), 1536);
        assert!(
            suite
                .tasks
                .iter()
                .all(|task| task.budget_micros == 9200 && task.base_budget_micros == Some(9200))
        );
        let tasks: std::collections::HashMap<&str, &EvalTask> = suite
            .tasks
            .iter()
            .map(|task| (task.id.as_str(), task))
            .collect();
        let rs02 = tasks["rs02-compare-runtime"];
        let keywords = rs02.acceptance_params["required_keywords"]
            .as_array()
            .unwrap();
        assert!(!keywords.iter().any(|keyword| keyword == "不是沙箱"));
        assert!(
            rs02.acceptance_params["required_any"]
                .as_array()
                .unwrap()
                .iter()
                .any(|keyword| keyword == "不是安全边界")
        );
        let r04 = &tasks["r04-archive-by-month"].acceptance_params["manifest"];
        assert_eq!(r04["normalizers"]["file"], "basename");
        assert_eq!(r04["normalizers"]["amount"], "number");
        let bd04 = tasks["bd04-far-image-ocr"];
        assert!(bd04.prompt.contains("不要编造金额"));
        assert!(bd04.prompt.contains("不要生成 manifest.csv"));
    }

    #[test]
    fn r01_token_candidate_uses_token_total_as_primary_budget() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../eval/suites/r0.1-token-candidate.json");
        let suite = EvalSuite::from_path(path).unwrap();
        assert_eq!(suite.tasks.len(), 48);
        assert_eq!(suite.k, 8);
        assert_eq!(suite.planned_runs(), 1536);
        assert!(
            suite
                .tasks
                .iter()
                .all(|task| task.budget_tokens == Some(40_305))
        );
        assert!(
            suite
                .tasks
                .iter()
                .all(|task| task.base_budget_micros.is_none())
        );
        assert!(suite.tasks.iter().all(|task| task.budget_micros == 9_200));
    }

    #[test]
    fn dev_suite_has_twenty_instance_isolated_tasks() {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../eval/suites");
        let dev = EvalSuite::from_path(base.join("dev-20.json")).unwrap();
        let r0 = EvalSuite::from_path(base.join("r0-main.json")).unwrap();
        assert_eq!(dev.tasks.len(), 20);
        assert_eq!(dev.k, 1);
        assert_eq!(dev.arms, Arm::ALL.to_vec());
        let r0_ids: HashSet<&str> = r0.tasks.iter().map(|task| task.id.as_str()).collect();
        let mut families = std::collections::BTreeMap::new();
        for task in &dev.tasks {
            *families.entry(task.family.clone()).or_insert(0) += 1;
            assert!(
                !r0_ids.contains(task.id.as_str()),
                "dev task {} overlaps the test set",
                task.id
            );
            assert!(task.fixture_dir.is_some(), "{} lacks fixtures", task.id);
            assert!(task.acceptance_script.is_some());
        }
        assert_eq!(families.len(), 5);
        assert!(families.values().all(|count| *count == 4), "{families:?}");
    }
}
