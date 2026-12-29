use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use sujinn_core::cost::PriceTable;
use sujinn_gateway::{
    GatewayConfig, GatewayPricing, GatewayState, MockToolCall, UsageLedger, router,
};
use tokio::net::TcpListener;

#[derive(Debug, Parser)]
#[command(name = "sujinn-gateway", version, about = "sujinn 开发模型网关")]
struct Cli {
    /// 监听地址
    #[arg(long, default_value = "127.0.0.1:8787")]
    listen: String,
    /// 模型名（/v1/models 与 mock 请求的默认值）
    #[arg(long, default_value = "sujinn-dev")]
    model: String,
    /// mock 模式的固定回复
    #[arg(long, default_value = "sujinn dev gateway mock reply")]
    mock_reply: String,
    /// 上游 OpenAI 兼容 base URL（含 /v1）；省略则使用 mock
    #[arg(long)]
    upstream_url: Option<String>,
    /// 用量 SQLite 文件；默认 gateway-usage.db
    #[arg(long, default_value = "gateway-usage.db")]
    usage_db: PathBuf,
    /// 可选价格表；配置后可用本地管理密钥签发带预算的短期任务令牌
    #[arg(long)]
    price_file: Option<PathBuf>,
    /// 价格表中的 provider 名；任务令牌预算按该 provider 计价
    #[arg(long, default_value = "sujinn-gateway")]
    price_provider: String,
    /// 拒绝未在网关登记的任务令牌（生产/E2E 模式）
    #[arg(long)]
    require_task_tokens: bool,
    /// mock 模式：第一次请求返回这个工具调用名（集成测试/联调用）
    #[arg(long)]
    mock_tool_name: Option<String>,
    /// mock 模式：工具调用的 JSON 参数
    #[arg(long)]
    mock_tool_args: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let cli = Cli::parse();
    let ledger = UsageLedger::open(&cli.usage_db)?;
    let upstream_api_key = std::env::var("SUJINN_GATEWAY_UPSTREAM_KEY").ok();
    let pricing = match cli.price_file {
        Some(path) => {
            let text = std::fs::read_to_string(&path)?;
            let table: PriceTable = serde_json::from_str(&text)?;
            Some(GatewayPricing {
                provider: cli.price_provider,
                table,
            })
        }
        None => None,
    };
    let task_token_admin = std::env::var("SUJINN_GATEWAY_ADMIN_TOKEN")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let mock_tool_call = match (cli.mock_tool_name, cli.mock_tool_args) {
        (Some(name), Some(arguments)) => Some(MockToolCall {
            name,
            arguments: serde_json::from_str(&arguments)?,
        }),
        (None, None) => None,
        _ => anyhow::bail!("--mock-tool-name and --mock-tool-args must be passed together"),
    };
    let state = GatewayState::new(
        GatewayConfig {
            model: cli.model,
            mock_reply: cli.mock_reply,
            upstream_base_url: cli.upstream_url,
            upstream_api_key,
            task_token_admin,
            pricing,
            require_task_tokens: cli.require_task_tokens,
            mock_tool_call,
        },
        ledger,
    )?;
    let listener = TcpListener::bind(&cli.listen).await?;
    tracing::info!(
        "sujinn gateway listening on http://{}",
        listener.local_addr()?
    );
    axum::serve(listener, router(state)).await?;
    Ok(())
}
