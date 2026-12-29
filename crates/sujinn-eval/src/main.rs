use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use sujinn_adapters::{AllowAll, DshAdapter, DshProviderConfig};
use sujinn_core::cost::{CostComponents, PriceTable, TaskOutcomeKind};
use sujinn_eval::{
    Arm, DshEvalBackend, EvalRun, EvalRunner, EvalSuite, ExperienceBank, PriceConfig,
    ScriptAcceptance, evaluate, read_runs,
};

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
    /// 校验经验库是否满足 R0 上线门禁（2 次验证成功、有害率 <5% 等）
    ValidateExperience {
        bank: PathBuf,
        /// 只做结构校验，允许未达门禁的合成/候选经验库
        #[arg(long)]
        allow_unverified: bool,
    },
    /// 从 runs.jsonl + suite.json 计算四臂报告
    Report { suite: PathBuf, runs: PathBuf },
    /// 用 DSH + 开发网关 + 独立验收执行四臂评测，并流式写入 runs.jsonl
    Run(Box<RunArgs>),
}

#[derive(Debug, Parser)]
struct RunArgs {
    /// 任务集 JSON
    suite: PathBuf,
    /// 输出目录：runs.jsonl / report.json / meta.json
    #[arg(long)]
    out: PathBuf,
    /// 开发模型网关根地址，例如 http://127.0.0.1:8787
    #[arg(long)]
    gateway_url: String,
    /// 价格表 JSON（PriceTable）
    #[arg(long)]
    price_file: PathBuf,
    /// DSH provider route 名
    #[arg(long, default_value = "sujinn-gateway")]
    provider: String,
    /// 模型名；同时写入 DSH provider route 和价格表查询
    #[arg(long, default_value = "sujinn-dev")]
    model: String,
    /// 固定工具 MCP 可执行文件；默认从 SUJINN_TOOLS_MCP_BIN / 当前可执行文件旁边 / PATH 查找
    #[arg(long)]
    tools_mcp_bin: Option<PathBuf>,
    /// Python 文档工具脚本；默认 runtime/python/doc_tools.py
    #[arg(long)]
    python_tools: Option<PathBuf>,
    /// 夹具根目录；默认 eval/fixtures
    #[arg(long)]
    fixture_root: Option<PathBuf>,
    /// 验收脚本根目录；默认 eval/acceptance
    #[arg(long)]
    acceptance_root: Option<PathBuf>,
    /// B/D 臂的冻结经验库 JSON；选择了 B 或 D 臂时必须提供
    #[arg(long)]
    experience: Option<PathBuf>,
    /// 允许使用未达到验证门禁的经验库（仅用于 smoke 联调）
    #[arg(long)]
    allow_unverified_experience: bool,
    /// Web allowlist 主机/域名（可重复）；省略时 Worker 的 web.search/web.fetch 不可用
    #[arg(long = "web-allow-host")]
    web_allow_hosts: Vec<String>,
    /// 受控搜索端点（需在 allowlist 内；省略时只启用 web.fetch）
    #[arg(long)]
    web_search_url: Option<String>,
    /// 保存搜索 API key 的环境变量名
    #[arg(long)]
    web_search_key_env: Option<String>,
    /// dsh 可执行文件；省略时使用 SUJINN_DSH_BIN 或 PATH 中的 dsh
    #[arg(long)]
    dsh_bin: Option<PathBuf>,
    /// 单次 run 超时（秒）
    #[arg(long, default_value_t = 120)]
    timeout_seconds: u64,
    /// 只运行这些任务 id（可重复）
    #[arg(long = "task")]
    tasks: Vec<String>,
    /// 只运行这些臂：A/B/C/D 或 no_memory/experience/equal_budget_retry/selective_injection
    #[arg(long = "arm")]
    arms: Vec<String>,
    /// 覆盖 K 次重复（用于 smoke；正式 R0 固定为 8）
    #[arg(long)]
    k: Option<u32>,
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn parse_arm(raw: &str) -> Result<Arm> {
    match raw.to_ascii_lowercase().as_str() {
        "a" | "no_memory" | "no-memory" => Ok(Arm::NoMemory),
        "b" | "experience" => Ok(Arm::Experience),
        "c" | "equal_budget_retry" | "equal-budget-retry" => Ok(Arm::EqualBudgetRetry),
        "d" | "selective_injection" | "selective-injection" => Ok(Arm::SelectiveInjection),
        other => bail!("unknown arm {other}; use A/B/C/D or an arm name"),
    }
}

fn filtered_suite(mut suite: EvalSuite, args: &RunArgs) -> Result<EvalSuite> {
    if !args.tasks.is_empty() {
        let wanted: std::collections::HashSet<&str> =
            args.tasks.iter().map(String::as_str).collect();
        let known: std::collections::HashSet<&str> =
            suite.tasks.iter().map(|task| task.id.as_str()).collect();
        if let Some(unknown) = wanted.iter().find(|id| !known.contains(**id)) {
            bail!("task {unknown} is not in suite {}", suite.name);
        }
        suite.tasks.retain(|task| wanted.contains(task.id.as_str()));
    }
    if !args.arms.is_empty() {
        let parsed: Result<Vec<Arm>> = args.arms.iter().map(|raw| parse_arm(raw)).collect();
        suite.arms = parsed?;
    }
    if let Some(k) = args.k {
        suite.k = k;
    }
    suite.validate()?;
    Ok(suite)
}

fn resolve_program(raw: &Path) -> Result<PathBuf> {
    if raw.components().count() > 1 || raw.is_absolute() {
        let path = fs::canonicalize(raw)
            .with_context(|| format!("resolve executable {}", raw.display()))?;
        if !path.is_file() {
            bail!("not a file: {}", path.display());
        }
        return Ok(path);
    }
    if let Some(path) = std::env::var_os("PATH") {
        for directory in std::env::split_paths(&path) {
            let candidate = directory.join(raw);
            if candidate.is_file() {
                return Ok(candidate);
            }
        }
    }
    bail!("cannot find executable {raw:?} in PATH")
}

fn default_tools_mcp() -> Result<PathBuf> {
    if let Some(path) = std::env::var_os("SUJINN_TOOLS_MCP_BIN") {
        return resolve_program(Path::new(&path));
    }
    if let Some(path) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("sujinn-tools-mcp")))
        .filter(|path| path.is_file())
    {
        return fs::canonicalize(&path).with_context(|| format!("canonicalize {}", path.display()));
    }
    let candidate = PathBuf::from("target/debug/sujinn-tools-mcp");
    if candidate.is_file() {
        return fs::canonicalize(candidate).context("canonicalize tools mcp");
    }
    resolve_program(Path::new("sujinn-tools-mcp"))
}

fn default_existing_path(given: Option<PathBuf>, default: &str, label: &str) -> Result<PathBuf> {
    let path = given.unwrap_or_else(|| PathBuf::from(default));
    let path =
        fs::canonicalize(&path).with_context(|| format!("resolve {label} {}", path.display()))?;
    if !path.exists() {
        bail!("{label} does not exist: {}", path.display());
    }
    Ok(path)
}

fn write_meta(path: &Path, meta: &serde_json::Value) -> Result<()> {
    let mut file = File::create(path)?;
    serde_json::to_writer_pretty(&mut file, meta)?;
    file.write_all(b"\n")?;
    Ok(())
}

fn unique_values(values: impl Iterator<Item = u64>) -> Vec<u64> {
    values.collect::<BTreeSet<_>>().into_iter().collect()
}

/// 记录预算场景。存在 `budget_tokens` 时，token 总量是主预算；货币预算
/// （actual/base）只作为成本诊断保留。旧 suite 没有 token 预算时仍以
/// `budget_micros` 为主（兼容 R0）。
fn budgets_meta(suite: &EvalSuite, base_price_available: bool) -> serde_json::Value {
    let actual = unique_values(suite.tasks.iter().map(|task| task.budget_micros));
    let tokens = unique_values(suite.tasks.iter().filter_map(|task| task.budget_tokens));
    let all_have_tokens =
        !tokens.is_empty() && suite.tasks.iter().all(|task| task.budget_tokens.is_some());
    let explicit_base = unique_values(
        suite
            .tasks
            .iter()
            .filter_map(|task| task.base_budget_micros),
    );
    let all_have_base = !explicit_base.is_empty()
        && suite
            .tasks
            .iter()
            .all(|task| task.base_budget_micros.is_some());
    let (base, base_budget_field, independent) = if all_have_base {
        (explicit_base, "base_budget_micros", true)
    } else {
        (actual.clone(), "budget_micros", false)
    };
    serde_json::json!({
        "primary": if all_have_tokens { "tokens" } else { "actual_time" },
        "tokens": {
            "metric_field": "tokens.total",
            "budget_field": "budget_tokens",
            "budget_tokens": tokens,
            "available": all_have_tokens,
            "primary": all_have_tokens
        },
        "actual": {
            "price_scenario": "actual_time",
            "cost_field": "cost_micros",
            "budget_field": "budget_micros",
            "budget_micros": actual,
            "available": true,
            "primary": !all_have_tokens
        },
        "base": {
            "price_scenario": "fixed_base",
            "cost_field": "base_cost_micros",
            "budget_field": base_budget_field,
            "budget_micros": base,
            "independent_budget": independent,
            "available": base_price_available,
            "primary": false
        }
    })
}

async fn run(args: RunArgs) -> Result<()> {
    let suite = filtered_suite(EvalSuite::from_path(&args.suite)?, &args)?;
    let price_text = fs::read_to_string(&args.price_file)
        .with_context(|| format!("read price file {}", args.price_file.display()))?;
    let price_table: PriceTable =
        serde_json::from_str(&price_text).context("parse price table JSON")?;
    // Fail before spending model budget if the price table lacks this route.
    price_table.price_for(&args.provider, &args.model)?;
    let base_pricing_available = price_table
        .price_for_base(&args.provider, &args.model)
        .is_ok();
    let budgets_meta = budgets_meta(&suite, base_pricing_available);

    let experience = match &args.experience {
        Some(path) => Some((path.clone(), ExperienceBank::from_path(path)?)),
        None => None,
    };
    if let Some((path, bank)) = &experience
        && !args.allow_unverified_experience
    {
        bank.validate_for_experiment().with_context(|| {
            format!(
                "experience bank {} is not valid for an R0 experiment; use --allow-unverified-experience only for smoke",
                path.display()
            )
        })?;
    }
    if suite
        .arms
        .iter()
        .any(|arm| matches!(arm, Arm::Experience | Arm::SelectiveInjection))
        && experience.is_none()
    {
        bail!("arms B (experience) and D (selective_injection) require --experience <bank.json>");
    }
    if args.web_search_url.is_some() && args.web_allow_hosts.is_empty() {
        bail!("--web-search-url requires at least one --web-allow-host");
    }
    let experience_meta = experience.as_ref().map(|(path, bank)| {
        serde_json::json!({
            "path": path,
            "name": bank.name,
            "version": bank.version,
            "cards": bank.cards.len(),
            "allow_unverified": args.allow_unverified_experience,
        })
    });

    let fixture_root = default_existing_path(args.fixture_root, "eval/fixtures", "fixture root")?;
    let acceptance_root =
        default_existing_path(args.acceptance_root, "eval/acceptance", "acceptance root")?;
    let python_tools = default_existing_path(
        args.python_tools,
        "runtime/python/doc_tools.py",
        "python tools script",
    )?;
    let tools_mcp = match args.tools_mcp_bin {
        Some(path) => resolve_program(&path)?,
        None => default_tools_mcp()?,
    };

    fs::create_dir_all(&args.out)
        .with_context(|| format!("create output dir {}", args.out.display()))?;
    // DSH 通过文件路径加载启动 patch 插件；相对路径会被当作 npm 包名。
    let out = fs::canonicalize(&args.out)
        .with_context(|| format!("resolve output dir {}", args.out.display()))?;
    if out.join("runs.jsonl").exists() {
        bail!(
            "{} already contains runs.jsonl; choose a new output directory",
            out.display()
        );
    }
    let runs_path = out.join("runs.jsonl");
    let report_path = out.join("report.json");
    let meta_path = out.join("meta.json");
    let work_root = out.join("work");
    let acp_root = out.join("acp");

    let gateway_url = args.gateway_url.trim_end_matches('/').to_string();
    let adapter = DshAdapter::new(acp_root, Arc::new(AllowAll));
    let adapter = match &args.dsh_bin {
        Some(bin) => adapter.with_command(resolve_program(bin)?),
        None => adapter,
    }
    .with_provider(DshProviderConfig {
        provider: args.provider.clone(),
        base_url: format!("{gateway_url}/v1"),
        model: args.model.clone(),
        api_key_env: sujinn_eval::TASK_TOKEN_ENV.into(),
        display_name: Some("sujinn eval gateway".into()),
    });
    let mut backend = DshEvalBackend::new(
        adapter,
        work_root,
        Arc::new(ScriptAcceptance::new(acceptance_root.clone())),
    )
    .with_gateway(gateway_url.clone())
    .with_fixture_root(fixture_root.clone())
    .with_tool_mcp(tools_mcp.clone(), Some(python_tools.clone()))
    .with_web_access(
        args.web_allow_hosts.clone(),
        args.web_search_url.clone(),
        args.web_search_key_env.clone(),
    )
    .with_price(PriceConfig {
        provider: args.provider.clone(),
        model: args.model.clone(),
        table: price_table.clone(),
    })
    .with_timeout(Duration::from_secs(args.timeout_seconds));
    if let Some((_, bank)) = experience {
        backend = backend.with_experience(Arc::new(bank));
    }
    let runner = EvalRunner::new(backend);
    let requests = EvalRunner::<DshEvalBackend>::plan(&suite);
    let started_at = now_seconds();

    let meta = serde_json::json!({
        "suite": suite.name,
        "suite_version": suite.version,
        "k": suite.k,
        "arms": suite.arms,
        "tasks": suite.tasks.len(),
        "planned_runs": requests.len(),
        "provider": args.provider,
        "model": args.model,
        "gateway_url": gateway_url,
        "price_table": {
            "id": price_table.id,
            "currency": price_table.currency,
            "effective_from": price_table.effective_from,
        },
        "price_file": args.price_file,
        "base_pricing": base_pricing_available,
        "budgets": budgets_meta,
        "fixture_root": fixture_root,
        "acceptance_root": acceptance_root,
        "tools_mcp": tools_mcp,
        "python_tools": python_tools,
        "experience": experience_meta,
        "web": {
            "allow_hosts": args.web_allow_hosts,
            "search_url": args.web_search_url,
            "search_key_env": args.web_search_key_env,
        },
        "started_at": started_at,
        "finished_at": null,
        "status": "running",
    });
    write_meta(&meta_path, &meta)?;

    let file = File::create(&runs_path)?;
    let mut writer = BufWriter::new(file);
    let mut runs = Vec::with_capacity(requests.len());
    for (index, request) in requests.iter().enumerate() {
        let run_id = request.run_id.clone();
        let task_id = request.task.id.clone();
        let family = request.task.family.clone();
        let arm = request.arm;
        let repeat_index = request.repeat_index;
        let budget_micros = request.task.budget_micros;
        let run = match runner.run_one(request.clone()).await {
            Ok(run) => run,
            Err(error) => {
                let failure = format!("backend_error: {error:#}");
                eprintln!(
                    "[{}/{}] {run_id} FAILED: {failure}",
                    index + 1,
                    requests.len()
                );
                EvalRun {
                    run_id,
                    task_id,
                    family,
                    arm,
                    repeat_index,
                    outcome: TaskOutcomeKind::Failed,
                    success_basis: None,
                    cost_micros: 0,
                    budget_micros,
                    token_budget: request.task.budget_tokens,
                    base_budget_micros: request.task.base_budget_micros,
                    base_cost_micros: None,
                    base_cost_components: None,
                    tokens: Default::default(),
                    cost_components: CostComponents::default(),
                    wall_ms: 0,
                    human_min: 0.0,
                    budget_exhausted: false,
                    token_budget_exhausted: false,
                    attempts: 1,
                    failure_class: Some(failure),
                }
            }
        };
        serde_json::to_writer(&mut writer, &run)?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        eprintln!(
            "[{}/{}] {} {}#{} outcome={:?} cost_micros={}{}",
            index + 1,
            requests.len(),
            run.run_id,
            run.task_id,
            run.repeat_index,
            run.outcome,
            run.cost_micros,
            run.failure_class
                .as_deref()
                .map(|failure| format!(" failure={failure}"))
                .unwrap_or_default()
        );
        runs.push(run);
    }
    writer.flush()?;
    drop(writer);

    let report = evaluate(&suite, &runs)?;
    let report_json = serde_json::to_string_pretty(&report)?;
    fs::write(&report_path, report_json + "\n")?;
    let finished_meta = serde_json::json!({
        "suite": suite.name,
        "suite_version": suite.version,
        "k": suite.k,
        "arms": suite.arms,
        "tasks": suite.tasks.len(),
        "planned_runs": requests.len(),
        "completed_runs": runs.len(),
        "provider": args.provider,
        "model": args.model,
        "gateway_url": gateway_url,
        "price_table": {
            "id": price_table.id,
            "currency": price_table.currency,
            "effective_from": price_table.effective_from,
        },
        "price_file": args.price_file,
        "base_pricing": base_pricing_available,
        "budgets": budgets_meta,
        "fixture_root": fixture_root,
        "acceptance_root": acceptance_root,
        "tools_mcp": tools_mcp,
        "python_tools": python_tools,
        "experience": experience_meta,
        "web": {
            "allow_hosts": args.web_allow_hosts,
            "search_url": args.web_search_url,
            "search_key_env": args.web_search_key_env,
        },
        "started_at": started_at,
        "finished_at": now_seconds(),
        "status": "completed",
        "runs_file": runs_path,
        "report_file": report_path,
    });
    write_meta(&meta_path, &finished_meta)?;

    println!(
        "wrote {} runs to {} and report to {}",
        runs.len(),
        runs_path.display(),
        report_path.display()
    );
    if report.primary_budget_unit.as_deref() == Some("tokens") {
        for arm in &report.all_arms {
            if let Some(success) = arm.success_at_token_budget {
                println!(
                    "{}: runs={} success@B_token={:.3} tokens_per_success={:?} total_tokens={} cache_hit={:?}",
                    arm.arm.label(),
                    arm.runs,
                    success,
                    arm.tokens_per_success_at_token_budget,
                    arm.total_tokens,
                    arm.cache_hit_rate
                );
            }
        }
    } else {
        for arm in &report.all_arms {
            println!(
                "{}: runs={} success@B={:.3} CPS@B={:?} cost_micros={}",
                arm.arm.label(),
                arm.runs,
                arm.success_at_budget,
                arm.cps_at_budget_micros,
                arm.total_cost_micros
            );
        }
        if let Some(base) = &report.base_pricing {
            for arm in &base.all_arms {
                println!(
                    "{} (base): runs={} success@B={:.3} CPS@B={:?} cost_micros={}",
                    arm.arm.label(),
                    arm.runs,
                    arm.success_at_budget,
                    arm.cps_at_budget_micros,
                    arm.total_cost_micros
                );
            }
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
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
        Command::ValidateExperience {
            bank,
            allow_unverified,
        } => {
            let bank = ExperienceBank::from_path(bank)?;
            if !allow_unverified {
                bank.validate_for_experiment()?;
            }
            println!(
                "experience bank {} v{}: {} cards ({} enabled), strict={}",
                bank.name,
                bank.version,
                bank.cards.len(),
                bank.cards.iter().filter(|card| card.enabled).count(),
                !allow_unverified
            );
        }
        Command::Report { suite, runs } => {
            let suite = EvalSuite::from_path(suite)?;
            let runs = read_runs(runs)?;
            let report = evaluate(&suite, &runs)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
        }
        Command::Run(args) => run(*args).await?,
    }
    Ok(())
}
