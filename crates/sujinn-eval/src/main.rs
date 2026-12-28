use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use sujinn_eval::{EvalSuite, evaluate, read_runs};

#[derive(Parser)]
#[command(name = "sujinn-eval", version, about = "sujinn R0 评测工具")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 校验任务集 JSON，并打印计划运行数
    Validate { suite: PathBuf },
    /// 从 runs.jsonl + suite.json 计算四臂报告
    Report { suite: PathBuf, runs: PathBuf },
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Validate { suite } => {
            let suite = EvalSuite::from_path(suite)?;
            println!(
                "suite {} v{}: {} tasks ({} main, {} boundary), k={}, arms={:?}, planned_runs={}",
                suite.name,
                suite.version,
                suite.tasks.len(),
                suite.main_tasks().count(),
                suite.boundary_tasks().count(),
                suite.k,
                suite.arms,
                suite.planned_runs()
            );
        }
        Command::Report { suite, runs } => {
            let suite = EvalSuite::from_path(suite)?;
            let runs = read_runs(runs)?;
            let report = evaluate(&suite, &runs)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
    }
    Ok(())
}
