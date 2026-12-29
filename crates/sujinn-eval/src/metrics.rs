//! 评测指标：success@B、CPS@B、成本分位、pass^K 等。

use std::collections::{BTreeMap, HashSet};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sujinn_core::cost::{CostComponents, TokenUsage};

use crate::{Arm, EvalRun, EvalSuite, TaskKind};

/// 任务级 bootstrap 重采样次数。固定 seed 保证报告可复现。
pub const BOOTSTRAP_REPETITIONS: u32 = 10_000;
pub const BOOTSTRAP_SEED: u64 = 0x5A17_E202_6122_8000;
/// 两个预注册价格场景：逐调用按实际时间选峰谷价 / 固定时间无关基础价。
pub const ACTUAL_TIME_SCENARIO: &str = "actual_time";
pub const FIXED_BASE_SCENARIO: &str = "fixed_base";

/// 单个臂的统计。金额单位为 micros；CPS 是每成功任务成本。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArmMetrics {
    pub arm: Arm,
    pub runs: usize,
    pub tasks: usize,
    /// 所有任务重复次数一致时给出该次数，否则为 None。
    pub repeats_per_task: Option<usize>,
    pub accepted_runs: usize,
    pub successes_at_budget: usize,
    pub success_at_budget: f64,
    /// 全部 run 花费 / 预算内成功 run 数；零成功为 None。
    pub cps_at_budget_micros: Option<f64>,
    /// 全部 run 花费 / accepted run 数；零 accepted 为 None。
    pub cps_accepted_micros: Option<f64>,
    pub total_cost_micros: u64,
    pub mean_cost_micros: Option<f64>,
    pub p50_cost_micros: Option<u64>,
    pub p90_cost_micros: Option<u64>,
    pub p99_cost_micros: Option<u64>,
    pub budget_exhausted_rate: f64,
    pub cache_hit_rate: Option<f64>,
    pub mean_wall_ms: Option<f64>,
    pub mean_human_min: Option<f64>,
    pub zero_success_tasks: usize,
    pub pass_at_1: f64,
    pub pass_pow_k: Option<f64>,
    pub failure_classes: BTreeMap<String, usize>,
    /// 所有 run 的 worker 会话总数。
    #[serde(default)]
    pub worker_attempts: usize,
    /// 重试次数 / 任务数；重试 = attempts-1 的总和。
    #[serde(default)]
    pub retry_rate: f64,
    /// 发生重试（attempts > 1）的 run 比例。
    #[serde(default)]
    pub retry_run_rate: f64,
    /// 任务级 bootstrap 95% CI：success@B。
    #[serde(default)]
    pub success_at_budget_ci95: Option<[f64; 2]>,
    /// 任务级 bootstrap 95% CI：CPS@B；某些重采样零成功时不报告。
    #[serde(default)]
    pub cps_at_budget_ci95_micros: Option<[f64; 2]>,
    /// 预算曲线：0.5B/0.75B/B/1.25B 下的 success@B。
    #[serde(default)]
    pub budget_curve: BTreeMap<String, f64>,
    /// 模型成本分项合计（micros）。
    #[serde(default)]
    pub total_cost_components: CostComponents,
    /// 所有 run 的总 token（含缓存读和推理 token）。
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mean_tokens: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p50_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p90_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p99_tokens: Option<u64>,
    /// 按 input_uncached/cache_read/cache_write/output/reasoning 汇总的 token 桶。
    #[serde(default)]
    pub total_token_usage: TokenUsage,
    /// 总 token 预算下的成功 run 数；未设置 token 预算时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub successes_at_token_budget: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_at_token_budget: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub success_at_token_budget_ci95: Option<[f64; 2]>,
    /// 全部 token ÷ token 预算内成功 run 数；零成功为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens_per_success_at_token_budget: Option<f64>,
    /// 未验收且 token 达到预算的 run 比例；未设置 token 预算时为 None。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget_exhausted_rate: Option<f64>,
    /// token 预算曲线（0.5B/0.75B/B/1.25B）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_budget_curve: Option<BTreeMap<String, f64>>,
}

impl ArmMetrics {
    /// 只统计该 arm 的 runs；`k` 用于 pass^K，要求每个任务恰好 k 次。
    pub fn from_runs(arm: Arm, runs: &[EvalRun], k: u32) -> Self {
        let arm_runs: Vec<&EvalRun> = runs.iter().filter(|run| run.arm == arm).collect();
        let run_count = arm_runs.len();
        let mut groups: BTreeMap<&str, Vec<&EvalRun>> = BTreeMap::new();
        for run in &arm_runs {
            groups.entry(run.task_id.as_str()).or_default().push(run);
        }

        let accepted_runs = arm_runs.iter().filter(|run| run.accepted()).count();
        let worker_attempts = arm_runs
            .iter()
            .map(|run| run.attempts.max(1) as usize)
            .sum::<usize>();
        let retried_runs = arm_runs
            .iter()
            .filter(|run| run.attempts.max(1) > 1)
            .count();
        let successes_at_budget = arm_runs
            .iter()
            .filter(|run| run.success_at_budget())
            .count();
        let total_cost_micros = arm_runs
            .iter()
            .map(|run| run.cost_micros)
            .fold(0u64, u64::saturating_add);
        let mut total_cost_components = CostComponents::default();
        let mut total_token_usage = TokenUsage::default();
        for run in &arm_runs {
            add_cost_components(&mut total_cost_components, &run.cost_components);
            add_token_usage(&mut total_token_usage, &run.tokens);
        }
        let costs: Vec<u64> = arm_runs.iter().map(|run| run.cost_micros).collect();
        let token_totals: Vec<u64> = arm_runs.iter().map(|run| run.tokens.total).collect();
        let total_tokens = token_totals.iter().copied().fold(0u64, u64::saturating_add);
        let token_budget_present =
            run_count > 0 && arm_runs.iter().all(|run| run.token_budget.is_some());
        let budget_exhausted = arm_runs
            .iter()
            .filter(|run| !run.accepted() && run.cost_micros >= run.budget_micros)
            .count();
        let failures = arm_runs
            .iter()
            .filter_map(|run| run.failure_class.as_deref())
            .fold(BTreeMap::new(), |mut counts, class| {
                *counts.entry(class.to_string()).or_insert(0) += 1;
                counts
            });

        let repeats_per_task = groups
            .values()
            .map(Vec::len)
            .next()
            .filter(|first| groups.values().all(|group| group.len() == *first));
        let pass_pow_k = {
            let expected = k as usize;
            if expected == 0
                || groups.is_empty()
                || groups.values().any(|group| group.len() != expected)
            {
                None
            } else {
                let fully_accepted = groups
                    .values()
                    .filter(|group| group.iter().all(|run| run.accepted()))
                    .count();
                Some(fully_accepted as f64 / groups.len() as f64)
            }
        };

        let zero_success_tasks = groups
            .values()
            .filter(|group| !group.iter().any(|run| run.success_at_budget()))
            .count();

        let clusters: Vec<TaskCluster> = groups
            .values()
            .map(|group| TaskCluster {
                runs: group.len(),
                successes: group.iter().filter(|run| run.success_at_budget()).count(),
                cost_micros: group
                    .iter()
                    .map(|run| run.cost_micros)
                    .fold(0u64, u64::saturating_add),
                token_successes: group
                    .iter()
                    .filter(|run| run.success_at_token_budget() == Some(true))
                    .count(),
                token_budget_available: token_budget_present,
            })
            .collect();
        let (success_at_budget_ci95, cps_at_budget_ci95_micros, success_at_token_budget_ci95) =
            bootstrap_arm_ci(&clusters);

        let budget_curve = [
            ("0.5B", 0.5_f64),
            ("0.75B", 0.75),
            ("B", 1.0),
            ("1.25B", 1.25),
        ]
        .into_iter()
        .map(|(label, scale)| {
            let successes = arm_runs
                .iter()
                .filter(|run| {
                    run.accepted() && run.cost_micros as f64 <= run.budget_micros as f64 * scale
                })
                .count();
            (label.to_string(), ratio(successes, run_count))
        })
        .collect();

        let total_cache_read = arm_runs
            .iter()
            .map(|run| u128::from(run.tokens.cache_read))
            .sum::<u128>();
        let total_cacheable = arm_runs
            .iter()
            .map(|run| {
                u128::from(run.tokens.input_uncached)
                    + u128::from(run.tokens.cache_read)
                    + u128::from(run.tokens.cache_write)
            })
            .sum::<u128>();

        let successes_at_token_budget = token_budget_present.then(|| {
            arm_runs
                .iter()
                .filter(|run| run.success_at_token_budget() == Some(true))
                .count()
        });
        let token_budget_exhausted_count = arm_runs
            .iter()
            .filter(|run| run.token_budget_exhausted)
            .count();
        let token_budget_curve = token_budget_present.then(|| {
            [
                ("0.5B", 0.5_f64),
                ("0.75B", 0.75),
                ("B", 1.0),
                ("1.25B", 1.25),
            ]
            .into_iter()
            .map(|(label, scale)| {
                let successes = arm_runs
                    .iter()
                    .filter(|run| {
                        run.accepted()
                            && run.token_budget.is_some_and(|budget| {
                                run.tokens.total as f64 <= budget as f64 * scale
                            })
                    })
                    .count();
                (label.to_string(), ratio(successes, run_count))
            })
            .collect()
        });

        Self {
            arm,
            runs: run_count,
            tasks: groups.len(),
            repeats_per_task,
            accepted_runs,
            successes_at_budget,
            success_at_budget: ratio(successes_at_budget, run_count),
            cps_at_budget_micros: ratio_f64(total_cost_micros, successes_at_budget),
            cps_accepted_micros: ratio_f64(total_cost_micros, accepted_runs),
            total_cost_micros,
            mean_cost_micros: ratio_f64(total_cost_micros, run_count),
            p50_cost_micros: percentile(&costs, 0.5),
            p90_cost_micros: percentile(&costs, 0.9),
            p99_cost_micros: percentile(&costs, 0.99),
            budget_exhausted_rate: ratio(budget_exhausted, run_count),
            cache_hit_rate: if total_cacheable > 0 {
                Some(total_cache_read as f64 / total_cacheable as f64)
            } else {
                None
            },
            mean_wall_ms: mean(arm_runs.iter().map(|run| run.wall_ms as f64), run_count),
            mean_human_min: mean(arm_runs.iter().map(|run| run.human_min), run_count),
            zero_success_tasks,
            pass_at_1: ratio(accepted_runs, run_count),
            pass_pow_k,
            failure_classes: failures,
            worker_attempts,
            retry_rate: if groups.is_empty() {
                0.0
            } else {
                (worker_attempts.saturating_sub(run_count) as f64) / groups.len() as f64
            },
            retry_run_rate: ratio(retried_runs, run_count),
            success_at_budget_ci95,
            cps_at_budget_ci95_micros,
            budget_curve,
            total_cost_components,
            total_tokens,
            mean_tokens: mean(token_totals.iter().map(|total| *total as f64), run_count),
            p50_tokens: percentile(&token_totals, 0.5),
            p90_tokens: percentile(&token_totals, 0.9),
            p99_tokens: percentile(&token_totals, 0.99),
            total_token_usage,
            successes_at_token_budget,
            success_at_token_budget: successes_at_token_budget
                .map(|successes| ratio(successes, run_count)),
            success_at_token_budget_ci95,
            tokens_per_success_at_token_budget: successes_at_token_budget
                .and_then(|successes| ratio_f64(total_tokens, successes)),
            token_budget_exhausted_rate: token_budget_present
                .then(|| ratio(token_budget_exhausted_count, run_count)),
            token_budget_curve,
        }
    }
}

fn add_token_usage(total: &mut TokenUsage, usage: &TokenUsage) {
    total.input_uncached = total.input_uncached.saturating_add(usage.input_uncached);
    total.cache_read = total.cache_read.saturating_add(usage.cache_read);
    total.cache_write = total.cache_write.saturating_add(usage.cache_write);
    total.output_text = total.output_text.saturating_add(usage.output_text);
    total.reasoning = total.reasoning.saturating_add(usage.reasoning);
    total.total = total
        .input_uncached
        .saturating_add(total.cache_read)
        .saturating_add(total.cache_write)
        .saturating_add(total.output_text)
        .saturating_add(total.reasoning);
}

fn add_cost_components(total: &mut CostComponents, components: &CostComponents) {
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

#[derive(Debug, Clone, Copy)]
struct TaskCluster {
    runs: usize,
    successes: usize,
    cost_micros: u64,
    token_successes: usize,
    token_budget_available: bool,
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.state;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        value ^ (value >> 31)
    }

    fn index(&mut self, length: usize) -> usize {
        (self.next_u64() % length as u64) as usize
    }

    fn coin(&mut self) -> bool {
        self.next_u64() & 1 == 0
    }
}

type BootstrapCis = (Option<[f64; 2]>, Option<[f64; 2]>, Option<[f64; 2]>);

fn bootstrap_arm_ci(clusters: &[TaskCluster]) -> BootstrapCis {
    if clusters.is_empty() {
        return (None, None, None);
    }
    let token_budget_available = clusters
        .iter()
        .all(|cluster| cluster.token_budget_available);
    let mut rng = SplitMix64::new(BOOTSTRAP_SEED);
    let mut success_samples = Vec::with_capacity(BOOTSTRAP_REPETITIONS as usize);
    let mut cps_samples = Vec::with_capacity(BOOTSTRAP_REPETITIONS as usize);
    let mut token_success_samples = Vec::with_capacity(BOOTSTRAP_REPETITIONS as usize);
    let mut all_cps_defined = true;
    for _ in 0..BOOTSTRAP_REPETITIONS {
        let mut runs = 0usize;
        let mut successes = 0usize;
        let mut token_successes = 0usize;
        let mut cost = 0u64;
        for _ in 0..clusters.len() {
            let cluster = clusters[rng.index(clusters.len())];
            runs += cluster.runs;
            successes += cluster.successes;
            token_successes += cluster.token_successes;
            cost = cost.saturating_add(cluster.cost_micros);
        }
        if runs > 0 {
            success_samples.push(successes as f64 / runs as f64);
            if token_budget_available {
                token_success_samples.push(token_successes as f64 / runs as f64);
            }
        }
        if successes > 0 {
            cps_samples.push(cost as f64 / successes as f64);
        } else {
            all_cps_defined = false;
        }
    }
    let success_ci = percentile_f64(&mut success_samples, 0.025)
        .zip(percentile_f64(&mut success_samples, 0.975))
        .map(|(low, high)| [low, high]);
    let cps_ci = all_cps_defined
        .then(|| {
            percentile_f64(&mut cps_samples, 0.025)
                .zip(percentile_f64(&mut cps_samples, 0.975))
                .map(|(low, high)| [low, high])
        })
        .flatten();
    let token_success_ci = token_budget_available
        .then(|| {
            percentile_f64(&mut token_success_samples, 0.025)
                .zip(percentile_f64(&mut token_success_samples, 0.975))
                .map(|(low, high)| [low, high])
        })
        .flatten();
    (success_ci, cps_ci, token_success_ci)
}

fn ratio(numerator: usize, denominator: usize) -> f64 {
    if denominator == 0 {
        0.0
    } else {
        numerator as f64 / denominator as f64
    }
}

fn ratio_f64(numerator: u64, denominator: usize) -> Option<f64> {
    (denominator > 0).then_some(numerator as f64 / denominator as f64)
}

fn mean(values: impl Iterator<Item = f64>, count: usize) -> Option<f64> {
    (count > 0).then(|| values.sum::<f64>() / count as f64)
}

/// 最近秩百分位；空集合返回 None。
fn percentile(values: &[u64], p: f64) -> Option<u64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_unstable();
    let rank = ((p * sorted.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    Some(sorted[rank])
}

/// 最近秩百分位（浮点）；空集合返回 None。
fn percentile_f64(values: &mut [f64], p: f64) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(|left, right| left.partial_cmp(right).unwrap_or(std::cmp::Ordering::Equal));
    let rank = ((p * values.len() as f64).ceil() as usize)
        .saturating_sub(1)
        .min(values.len() - 1);
    Some(values[rank])
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairedComparison {
    pub left: Arm,
    pub right: Arm,
    pub metric: String,
    pub tasks: usize,
    pub left_mean: Option<f64>,
    pub right_mean: Option<f64>,
    /// left - right，按任务先聚合再平均。
    pub difference: Option<f64>,
    pub ci95: Option<[f64; 2]>,
    /// 任务级符号翻转置换检验的双侧 p 值。
    pub permutation_p_value: Option<f64>,
}

/// 报告；主集和边界集分开列出。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EvalReport {
    pub suite: String,
    pub suite_version: String,
    pub k: u32,
    pub planned_runs: u64,
    pub all_arms: Vec<ArmMetrics>,
    pub main_arms: Vec<ArmMetrics>,
    pub boundary_arms: Vec<ArmMetrics>,
    pub comparisons: Vec<PairedComparison>,
    pub main_comparisons: Vec<PairedComparison>,
    pub boundary_comparisons: Vec<PairedComparison>,
    /// `tokens` when every run has a token budget, otherwise `micros`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_budget_unit: Option<String>,
    /// Paired success@B comparisons using the token budget.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub token_comparisons: Vec<PairedComparison>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub main_token_comparisons: Vec<PairedComparison>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub boundary_token_comparisons: Vec<PairedComparison>,
    pub bootstrap_repetitions: u32,
    pub bootstrap_seed: u64,
    /// 本报告使用的价格场景；旧报告没有该字段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pricing_scenario: Option<String>,
    /// 同一批 runs 在固定基础价（time_of_day=null）下的完整报告；
    /// 只有所有 run 都有 base cost 时才生成。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_pricing: Option<Box<EvalReport>>,
}

/// 校验 suite 与 runs 的归属关系，然后按 suite.arms 计算各臂指标。
pub fn evaluate(suite: &EvalSuite, runs: &[EvalRun]) -> Result<EvalReport> {
    let mut report = evaluate_core(suite, runs, ACTUAL_TIME_SCENARIO)?;
    // token 预算为主时不生成价格场景的嵌套报告，避免把已降级的价格预算
    // 再当成第二条主口径；需要时仍可在无 token 预算的 R0 兼容 suite 上生成。
    if !runs.is_empty()
        && runs.iter().all(|run| run.token_budget.is_none())
        && runs.iter().all(|run| run.base_cost_micros.is_some())
    {
        let base_runs: Vec<EvalRun> = runs
            .iter()
            .map(|run| {
                let mut base = run.clone();
                base.cost_micros = run.base_cost_micros.unwrap_or_default();
                base.budget_micros = run.base_budget_micros.unwrap_or(run.budget_micros);
                base.base_budget_micros = None;
                base.cost_components = run.base_cost_components.clone().unwrap_or_default();
                base.base_cost_micros = None;
                base.base_cost_components = None;
                base.budget_exhausted = !base.accepted() && base.cost_micros >= base.budget_micros;
                base
            })
            .collect();
        report.base_pricing = Some(Box::new(evaluate_core(
            suite,
            &base_runs,
            FIXED_BASE_SCENARIO,
        )?));
    }
    Ok(report)
}

fn evaluate_core(
    suite: &EvalSuite,
    runs: &[EvalRun],
    pricing_scenario: &str,
) -> Result<EvalReport> {
    let known_tasks: HashSet<&str> = suite.tasks.iter().map(|task| task.id.as_str()).collect();
    let known_arms: HashSet<Arm> = suite.arms.iter().copied().collect();
    for run in runs {
        if !known_tasks.contains(run.task_id.as_str()) {
            bail!("run {} references unknown task {}", run.run_id, run.task_id);
        }
        if !known_arms.contains(&run.arm) {
            bail!("run {} references unknown arm {:?}", run.run_id, run.arm);
        }
    }

    let main_ids: HashSet<&str> = suite
        .tasks
        .iter()
        .filter(|task| task.kind == TaskKind::Main)
        .map(|task| task.id.as_str())
        .collect();
    let boundary_ids: HashSet<&str> = suite
        .tasks
        .iter()
        .filter(|task| task.kind == TaskKind::Boundary)
        .map(|task| task.id.as_str())
        .collect();
    let main_runs: Vec<EvalRun> = runs
        .iter()
        .filter(|run| main_ids.contains(run.task_id.as_str()))
        .cloned()
        .collect();
    let boundary_runs: Vec<EvalRun> = runs
        .iter()
        .filter(|run| boundary_ids.contains(run.task_id.as_str()))
        .cloned()
        .collect();

    let metrics = |selected: &[EvalRun]| -> Vec<ArmMetrics> {
        suite
            .arms
            .iter()
            .map(|arm| ArmMetrics::from_runs(*arm, selected, suite.k))
            .collect()
    };
    let token_budget_available =
        !runs.is_empty() && runs.iter().all(|run| run.token_budget.is_some());
    let primary_budget_unit = if token_budget_available {
        "tokens"
    } else {
        "micros"
    };
    Ok(EvalReport {
        suite: suite.name.clone(),
        suite_version: suite.version.clone(),
        k: suite.k,
        planned_runs: suite.planned_runs(),
        all_arms: metrics(runs),
        main_arms: metrics(&main_runs),
        boundary_arms: metrics(&boundary_runs),
        comparisons: comparisons(suite, runs),
        main_comparisons: comparisons(suite, &main_runs),
        boundary_comparisons: comparisons(suite, &boundary_runs),
        primary_budget_unit: Some(primary_budget_unit.to_string()),
        token_comparisons: if token_budget_available {
            token_comparisons(suite, runs)
        } else {
            Vec::new()
        },
        main_token_comparisons: if token_budget_available {
            token_comparisons(suite, &main_runs)
        } else {
            Vec::new()
        },
        boundary_token_comparisons: if token_budget_available {
            token_comparisons(suite, &boundary_runs)
        } else {
            Vec::new()
        },
        bootstrap_repetitions: BOOTSTRAP_REPETITIONS,
        bootstrap_seed: BOOTSTRAP_SEED,
        pricing_scenario: Some(pricing_scenario.to_string()),
        base_pricing: None,
    })
}

fn task_success_rates(runs: &[EvalRun], arm: Arm) -> BTreeMap<String, f64> {
    let mut sums: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for run in runs.iter().filter(|run| run.arm == arm) {
        let entry = sums.entry(run.task_id.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += usize::from(run.success_at_budget());
    }
    sums.into_iter()
        .map(|(task, (runs, successes))| {
            (
                task,
                if runs == 0 {
                    0.0
                } else {
                    successes as f64 / runs as f64
                },
            )
        })
        .collect()
}

fn task_token_success_rates(runs: &[EvalRun], arm: Arm) -> BTreeMap<String, f64> {
    let mut sums: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for run in runs
        .iter()
        .filter(|run| run.arm == arm && run.token_budget.is_some())
    {
        let entry = sums.entry(run.task_id.clone()).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += usize::from(run.success_at_token_budget() == Some(true));
    }
    sums.into_iter()
        .map(|(task, (runs, successes))| {
            (
                task,
                if runs == 0 {
                    0.0
                } else {
                    successes as f64 / runs as f64
                },
            )
        })
        .collect()
}

fn success_rates_by_arm(
    suite: &EvalSuite,
    runs: &[EvalRun],
    token_budget: bool,
) -> Vec<(Arm, BTreeMap<String, f64>)> {
    suite
        .arms
        .iter()
        .map(|arm| {
            let rates = if token_budget {
                task_token_success_rates(runs, *arm)
            } else {
                task_success_rates(runs, *arm)
            };
            (*arm, rates)
        })
        .collect()
}

fn comparisons(suite: &EvalSuite, runs: &[EvalRun]) -> Vec<PairedComparison> {
    comparisons_from_rates(
        success_rates_by_arm(suite, runs, false),
        "success_at_budget",
    )
}

fn token_comparisons(suite: &EvalSuite, runs: &[EvalRun]) -> Vec<PairedComparison> {
    comparisons_from_rates(
        success_rates_by_arm(suite, runs, true),
        "success_at_token_budget",
    )
}

fn comparisons_from_rates(
    rates: Vec<(Arm, BTreeMap<String, f64>)>,
    metric: &str,
) -> Vec<PairedComparison> {
    let mut output = Vec::new();
    for left_index in 0..rates.len() {
        for right_index in left_index + 1..rates.len() {
            let (left_arm, left_rates) = &rates[left_index];
            let (right_arm, right_rates) = &rates[right_index];
            let mut diffs = Vec::new();
            let mut left_sum = 0.0;
            let mut right_sum = 0.0;
            for (task, left) in left_rates {
                if let Some(right) = right_rates.get(task) {
                    left_sum += left;
                    right_sum += right;
                    diffs.push(left - right);
                }
            }
            let task_count = diffs.len();
            let (left_mean, right_mean, difference, ci95, p_value) = if task_count == 0 {
                (None, None, None, None, None)
            } else {
                let left_mean = Some(left_sum / task_count as f64);
                let right_mean = Some(right_sum / task_count as f64);
                let observed = diffs.iter().sum::<f64>() / task_count as f64;
                let difference = Some(observed);
                let mut rng = SplitMix64::new(
                    BOOTSTRAP_SEED ^ ((left_index as u64) << 32) ^ right_index as u64,
                );
                let mut samples = Vec::with_capacity(BOOTSTRAP_REPETITIONS as usize);
                for _ in 0..BOOTSTRAP_REPETITIONS {
                    let mut sum = 0.0;
                    for _ in 0..task_count {
                        sum += diffs[rng.index(task_count)];
                    }
                    samples.push(sum / task_count as f64);
                }
                let ci95 = percentile_f64(&mut samples, 0.025)
                    .zip(percentile_f64(&mut samples, 0.975))
                    .map(|(low, high)| [low, high]);
                let mut extreme = 0u32;
                for _ in 0..BOOTSTRAP_REPETITIONS {
                    let mut sum = 0.0;
                    for diff in &diffs {
                        sum += if rng.coin() { *diff } else { -*diff };
                    }
                    if (sum / task_count as f64).abs() + 1e-12 >= observed.abs() {
                        extreme += 1;
                    }
                }
                let p_value =
                    Some((f64::from(extreme) + 1.0) / (f64::from(BOOTSTRAP_REPETITIONS) + 1.0));
                (left_mean, right_mean, difference, ci95, p_value)
            };
            output.push(PairedComparison {
                left: *left_arm,
                right: *right_arm,
                metric: metric.into(),
                tasks: task_count,
                left_mean,
                right_mean,
                difference,
                ci95,
                permutation_p_value: p_value,
            });
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sujinn_core::cost::TokenUsage;

    fn run(task: &str, arm: Arm, repeat: u32, accepted: bool, cost: u64) -> EvalRun {
        EvalRun {
            run_id: format!("{task}-{}-{repeat}", arm.label()),
            task_id: task.into(),
            family: "unit".into(),
            arm,
            repeat_index: repeat,
            outcome: if accepted {
                sujinn_core::cost::TaskOutcomeKind::Accepted
            } else {
                sujinn_core::cost::TaskOutcomeKind::Failed
            },
            success_basis: accepted.then(|| "test".to_string()),
            cost_micros: cost,
            budget_micros: 500,
            token_budget: None,
            base_budget_micros: None,
            base_cost_micros: None,
            base_cost_components: None,
            tokens: TokenUsage::new(90, 10, 0, 5, 0),
            cost_components: CostComponents::default(),
            wall_ms: 1_000,
            human_min: 0.0,
            budget_exhausted: false,
            token_budget_exhausted: false,
            attempts: 1,
            failure_class: (!accepted).then(|| "test_failed".to_string()),
        }
    }

    fn suite() -> EvalSuite {
        serde_json::from_value(json!({
            "name": "metrics",
            "version": "1",
            "k": 2,
            "arms": ["no_memory", "experience"],
            "tasks": [
                {"id": "t1", "family": "f", "title": "1", "prompt": "1", "budget_micros": 500, "kind": "main"},
                {"id": "t2", "family": "f", "title": "2", "prompt": "2", "budget_micros": 500, "kind": "boundary"}
            ]
        }))
        .unwrap()
    }

    #[test]
    fn arm_metrics_follow_standard() {
        let runs = vec![
            run("t1", Arm::NoMemory, 0, true, 100),
            run("t1", Arm::NoMemory, 1, true, 200),
            run("t2", Arm::NoMemory, 0, true, 600),
            run("t2", Arm::NoMemory, 1, false, 300),
        ];
        let metrics = ArmMetrics::from_runs(Arm::NoMemory, &runs, 2);
        assert_eq!(metrics.runs, 4);
        assert_eq!(metrics.tasks, 2);
        assert_eq!(metrics.accepted_runs, 3);
        assert_eq!(metrics.successes_at_budget, 2);
        assert_eq!(metrics.success_at_budget, 0.5);
        assert_eq!(metrics.cps_at_budget_micros, Some(600.0));
        assert_eq!(metrics.cps_accepted_micros, Some(400.0));
        assert_eq!(metrics.total_cost_micros, 1_200);
        assert_eq!(metrics.pass_at_1, 0.75);
        assert_eq!(metrics.pass_pow_k, Some(0.5));
        assert_eq!(metrics.zero_success_tasks, 1);
        assert_eq!(metrics.cache_hit_rate, Some(0.1));
        assert_eq!(metrics.failure_classes.get("test_failed"), Some(&1));
        assert_eq!(metrics.budget_curve.get("0.5B"), Some(&0.5));
        assert_eq!(metrics.budget_curve.get("1.25B"), Some(&0.75));
        let ci = metrics.success_at_budget_ci95.unwrap();
        assert!(ci[0] <= 0.5 && 0.5 <= ci[1], "{ci:?}");
    }

    #[test]
    fn token_budget_metrics_and_cache_hit_are_reported() {
        let suite: EvalSuite = serde_json::from_value(json!({
            "name": "tokens",
            "version": "1",
            "k": 2,
            "arms": ["no_memory", "experience"],
            "tasks": [{
                "id": "t1",
                "family": "f",
                "title": "1",
                "prompt": "1",
                "budget_micros": 500,
                "budget_tokens": 150
            }]
        }))
        .unwrap();
        let mut a0 = run("t1", Arm::NoMemory, 0, true, 100);
        a0.token_budget = Some(150);
        a0.tokens = TokenUsage::new(20, 80, 0, 10, 0);
        let mut a1 = run("t1", Arm::NoMemory, 1, false, 100);
        a1.token_budget = Some(150);
        a1.token_budget_exhausted = true;
        a1.tokens = TokenUsage::new(20, 150, 0, 20, 10);
        let mut b0 = run("t1", Arm::Experience, 0, true, 100);
        b0.token_budget = Some(150);
        b0.tokens = TokenUsage::new(10, 50, 0, 5, 0);
        let mut b1 = run("t1", Arm::Experience, 1, true, 100);
        b1.token_budget = Some(150);
        b1.tokens = TokenUsage::new(10, 30, 0, 5, 0);
        let runs = vec![a0, a1, b0, b1];

        let report = evaluate(&suite, &runs).unwrap();
        assert_eq!(report.primary_budget_unit.as_deref(), Some("tokens"));
        let no_memory = report
            .all_arms
            .iter()
            .find(|arm| arm.arm == Arm::NoMemory)
            .unwrap();
        assert_eq!(no_memory.successes_at_token_budget, Some(1));
        assert_eq!(no_memory.success_at_token_budget, Some(0.5));
        assert_eq!(no_memory.total_tokens, 310);
        assert_eq!(no_memory.tokens_per_success_at_token_budget, Some(310.0));
        assert_eq!(no_memory.token_budget_exhausted_rate, Some(0.5));
        assert_eq!(
            no_memory.token_budget_curve.as_ref().unwrap().get("0.5B"),
            Some(&0.0)
        );
        assert_eq!(
            no_memory.token_budget_curve.as_ref().unwrap().get("B"),
            Some(&0.5)
        );
        assert_eq!(no_memory.total_token_usage.cache_read, 230);
        assert_eq!(no_memory.total_tokens, no_memory.total_token_usage.total);
        let cache_hit = no_memory.cache_hit_rate.unwrap();
        assert!((cache_hit - 230.0 / 270.0).abs() < 1e-12);
        assert!(no_memory.success_at_token_budget_ci95.is_some());

        let experience = report
            .all_arms
            .iter()
            .find(|arm| arm.arm == Arm::Experience)
            .unwrap();
        assert_eq!(experience.successes_at_token_budget, Some(2));
        assert_eq!(experience.success_at_token_budget, Some(1.0));
        assert_eq!(experience.total_tokens, 110);

        let comparison = report
            .token_comparisons
            .iter()
            .find(|comparison| {
                comparison.left == Arm::NoMemory && comparison.right == Arm::Experience
            })
            .unwrap();
        assert_eq!(comparison.metric, "success_at_token_budget");
        assert_eq!(comparison.difference, Some(-0.5));
    }

    #[test]
    fn duplicate_or_missing_k_makes_pass_pow_k_none() {
        let runs = vec![run("t1", Arm::NoMemory, 0, true, 100)];
        let metrics = ArmMetrics::from_runs(Arm::NoMemory, &runs, 2);
        assert_eq!(metrics.pass_pow_k, None);
    }

    #[test]
    fn retry_rate_counts_extra_worker_sessions_per_task() {
        let mut retried = run("t1", Arm::EqualBudgetRetry, 0, true, 100);
        retried.attempts = 3;
        let metrics = ArmMetrics::from_runs(Arm::EqualBudgetRetry, &[retried], 1);
        assert_eq!(metrics.worker_attempts, 3);
        assert_eq!(metrics.retry_rate, 2.0);
        assert_eq!(metrics.retry_run_rate, 1.0);
        let metrics =
            ArmMetrics::from_runs(Arm::NoMemory, &[run("t1", Arm::NoMemory, 0, true, 100)], 1);
        assert_eq!(metrics.worker_attempts, 1);
        assert_eq!(metrics.retry_rate, 0.0);
        assert_eq!(metrics.retry_run_rate, 0.0);
    }

    #[test]
    fn base_pricing_report_uses_fixed_base_costs() {
        let with_base = |task, arm, repeat, base| {
            let mut value = run(task, arm, repeat, true, 600);
            value.base_cost_micros = Some(base);
            value.base_cost_components = Some(CostComponents::default());
            value
        };
        let runs = vec![
            with_base("t1", Arm::NoMemory, 0, 100),
            with_base("t1", Arm::NoMemory, 1, 600),
            with_base("t1", Arm::Experience, 0, 100),
            with_base("t1", Arm::Experience, 1, 100),
        ];
        let report = evaluate(&suite(), &runs).unwrap();
        let base = report.base_pricing.as_ref().expect("base pricing report");
        let no_memory = base
            .all_arms
            .iter()
            .find(|arm| arm.arm == Arm::NoMemory)
            .unwrap();
        let experience = base
            .all_arms
            .iter()
            .find(|arm| arm.arm == Arm::Experience)
            .unwrap();
        assert_eq!(no_memory.successes_at_budget, 1);
        assert_eq!(no_memory.success_at_budget, 0.5);
        assert_eq!(experience.successes_at_budget, 2);
        assert_eq!(experience.success_at_budget, 1.0);
    }

    #[test]
    fn base_pricing_report_uses_independent_base_budgets() {
        let suite: EvalSuite = serde_json::from_value(json!({
            "name": "dual-budget",
            "version": "1",
            "k": 4,
            "arms": ["no_memory"],
            "tasks": [{
                "id": "t1",
                "family": "f",
                "title": "1",
                "prompt": "1",
                "budget_micros": 500,
                "base_budget_micros": 300
            }]
        }))
        .unwrap();
        let with_costs = |repeat, actual, base| {
            let mut value = run("t1", Arm::NoMemory, repeat, true, actual);
            value.base_budget_micros = Some(300);
            value.base_cost_micros = Some(base);
            value.base_cost_components = Some(CostComponents::default());
            value
        };
        // 实际预算下 2/4 成功；固定基础价预算与成本下 3/4 成功。
        let runs = vec![
            with_costs(0, 400, 350),
            with_costs(1, 400, 200),
            with_costs(2, 600, 200),
            with_costs(3, 600, 100),
        ];
        let report = evaluate(&suite, &runs).unwrap();
        assert_eq!(
            report.pricing_scenario.as_deref(),
            Some(ACTUAL_TIME_SCENARIO)
        );
        let actual = &report.all_arms[0];
        assert_eq!(actual.successes_at_budget, 2);
        assert_eq!(actual.success_at_budget, 0.5);
        let base = report.base_pricing.as_ref().expect("base pricing report");
        assert_eq!(base.pricing_scenario.as_deref(), Some(FIXED_BASE_SCENARIO));
        let base_metrics = &base.all_arms[0];
        assert_eq!(base_metrics.successes_at_budget, 3);
        assert_eq!(base_metrics.success_at_budget, 0.75);
        assert_eq!(base_metrics.total_cost_micros, 850);
    }

    #[test]
    fn cost_components_are_aggregated_per_arm() {
        let mut first = run("t1", Arm::NoMemory, 0, true, 100);
        first.cost_components.input_uncached = 60;
        first.cost_components.output = 40;
        let mut second = run("t1", Arm::NoMemory, 1, true, 100);
        second.cost_components.cache_read = 30;
        second.cost_components.output = 70;
        let metrics = ArmMetrics::from_runs(Arm::NoMemory, &[first, second], 2);
        assert_eq!(metrics.total_cost_components.input_uncached, 60);
        assert_eq!(metrics.total_cost_components.cache_read, 30);
        assert_eq!(metrics.total_cost_components.output, 110);
    }

    #[test]
    fn report_splits_main_and_boundary() {
        let suite = suite();
        let runs = vec![
            run("t1", Arm::NoMemory, 0, true, 100),
            run("t1", Arm::NoMemory, 1, true, 100),
            run("t2", Arm::Experience, 0, true, 100),
            run("t2", Arm::Experience, 1, true, 100),
        ];
        let report = evaluate(&suite, &runs).unwrap();
        assert_eq!(report.planned_runs, 8);
        assert_eq!(report.all_arms.len(), 2);
        let main = report
            .main_arms
            .iter()
            .find(|metrics| metrics.arm == Arm::NoMemory)
            .unwrap();
        assert_eq!(main.successes_at_budget, 2);
        let boundary = report
            .boundary_arms
            .iter()
            .find(|metrics| metrics.arm == Arm::Experience)
            .unwrap();
        assert_eq!(boundary.successes_at_budget, 2);
    }

    #[test]
    fn paired_comparison_uses_task_clusters() {
        let suite = suite();
        let runs = vec![
            run("t1", Arm::NoMemory, 0, true, 100),
            run("t1", Arm::NoMemory, 1, true, 100),
            run("t2", Arm::NoMemory, 0, true, 100),
            run("t2", Arm::NoMemory, 1, true, 100),
            run("t1", Arm::Experience, 0, true, 100),
            run("t1", Arm::Experience, 1, false, 100),
            run("t2", Arm::Experience, 0, true, 100),
            run("t2", Arm::Experience, 1, false, 100),
        ];
        let report = evaluate(&suite, &runs).unwrap();
        let comparison = report
            .comparisons
            .iter()
            .find(|comparison| {
                comparison.left == Arm::NoMemory && comparison.right == Arm::Experience
            })
            .unwrap();
        assert_eq!(comparison.tasks, 2);
        assert_eq!(comparison.left_mean, Some(1.0));
        assert_eq!(comparison.right_mean, Some(0.5));
        assert_eq!(comparison.difference, Some(0.5));
        assert_eq!(comparison.ci95, Some([0.5, 0.5]));
        let p = comparison.permutation_p_value.unwrap();
        assert!((0.0..=1.0).contains(&p), "p={p}");
        // Same inputs + fixed seed must produce the same report.
        assert_eq!(report, evaluate(&suite, &runs).unwrap());
        assert_eq!(report.bootstrap_repetitions, BOOTSTRAP_REPETITIONS);
    }

    #[test]
    fn unknown_runs_are_rejected() {
        let suite = suite();
        let runs = vec![run("missing", Arm::NoMemory, 0, true, 100)];
        assert!(evaluate(&suite, &runs).is_err());
    }
}
