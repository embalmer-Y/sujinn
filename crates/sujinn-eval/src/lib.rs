//! sujinn 评测（R0）。
//!
//! 这一层先定义可复现的任务集、四臂、每次 run 的记录和成本/成功率统计。
//! 真实 Agent 执行器（DSH + 开发网关）在后续迭代接入；统计算法和报告格式
//! 不依赖具体模型提供方。

pub mod dsh_backend;
pub mod experience;
pub mod metrics;
pub mod model;
pub mod runner;

pub use dsh_backend::{
    AcceptanceVerifier, DshEvalBackend, PriceConfig, ScriptAcceptance, TASK_TOKEN_ENV, Verification,
};
pub use experience::{ExperienceBank, ExperienceCard, InjectionMode};
pub use metrics::{
    ArmMetrics, BOOTSTRAP_REPETITIONS, BOOTSTRAP_SEED, EvalReport, PairedComparison, evaluate,
};
pub use model::{Arm, EvalRun, EvalSuite, EvalTask, TaskKind, planned_runs, read_runs};
pub use runner::{EvalBackend, EvalRunner, RunOutput, RunRequest};
