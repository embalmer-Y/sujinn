use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sujinn_adapters::{
    Adapters, AgentAdapter, DshAdapter, DshProviderConfig, McpServerConfig, PermissionDecider,
    StubAdapter,
};
use sujinn_core::memory::Memory;
use sujinn_core::{AuthStore, Db, EventLog, InstanceLock, Paths, Secrets};
use sujinn_proto::pairing;
use tokio_util::sync::CancellationToken;
use tracing_subscriber::EnvFilter;

mod approval;
mod auth;
mod chat;
mod conn;
mod http;
mod lead;
mod orchestrator;
mod policy;
mod rpc;
mod state;
mod tokens;

use auth::ServerAuth;
use state::{AppState, ServerOptions};

#[derive(Parser)]
#[command(name = "sujinnd", version, about = "sujinn 服务端")]
struct Cli {
    /// 数据目录，默认 $SUJINN_HOME 或 ~/.sujinn
    #[arg(long, global = true)]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 启动服务
    Serve(ServeArgs),
    /// 检查运行环境
    Doctor,
    /// 生成配对链接
    Pair {
        /// 设备标签，例如 laptop
        #[arg(long)]
        label: Option<String>,
        /// 票据有效期，秒
        #[arg(long, default_value_t = 600)]
        ttl: u64,
    },
    /// 列出设备
    Devices,
    /// 撤销设备
    Revoke { device_id: String },
    /// 管理文件密钥（不经过会话，不打印密钥值）
    Secret {
        #[command(subcommand)]
        action: SecretAction,
    },
}

#[derive(Subcommand)]
enum SecretAction {
    /// 从 stdin 读取值并保存
    Set { name: String },
    /// 列出磁盘上保存的密钥名
    List,
    /// 查看某些名字是否已设置（不返回值）
    Status { names: Vec<String> },
    /// 删除一个密钥
    Remove { name: String },
}

#[derive(clap::Args)]
struct ServeArgs {
    /// 监听地址。省略时用设置 server.bind（默认只监听 loopback）
    #[arg(long)]
    bind: Option<String>,
    /// 监听端口；0 表示由系统分配。省略时用设置 server.port
    #[arg(long)]
    port: Option<u16>,
    /// 不监听 Unix socket
    #[arg(long)]
    no_unix: bool,
    /// 允许在非 loopback 地址上明文监听
    #[arg(long)]
    allow_insecure: bool,
    /// 接受公网源地址。默认只接受 loopback、私网和 Tailscale 地址段
    #[arg(long)]
    allow_public: bool,
    /// 对外公布的地址，例如 https://sujinn.example.com
    #[arg(long)]
    public_url: Option<String>,
    /// 额外允许的浏览器 Origin，可重复
    #[arg(long = "allowed-origin")]
    allowed_origin: Vec<String>,
    /// 额外允许的 Host，可重复
    #[arg(long = "allowed-host")]
    allowed_host: Vec<String>,
    /// 主 Bot 的后端：dsh 或 stub。省略时用设置 lead.backend
    #[arg(long)]
    lead: Option<String>,
    /// 浏览器聊天页的构建产物目录。默认 SUJINN_WEB_DIST，或 ./web/dist
    #[arg(long)]
    web_dist: Option<PathBuf>,
}

/// 运行时元数据，写在权限 600 的 `run/sujinnd.json` 里，供本机客户端发现服务端和取运行时令牌。
#[derive(Debug, Serialize, Deserialize)]
struct RuntimeMetadata {
    pid: u32,
    socket: Option<String>,
    bind: String,
    port: u16,
    auth_token: String,
    started_at: i64,
    protocol: u32,
    version: String,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    let cli = Cli::parse();
    let home = cli.home.as_deref();
    match cli.command {
        Command::Serve(args) => serve(args, home).await,
        Command::Doctor => doctor(home),
        Command::Pair { label, ttl } => pair(home, label, ttl),
        Command::Devices => devices(home),
        Command::Revoke { device_id } => revoke(home, &device_id),
        Command::Secret { action } => secret(home, action),
    }
}

async fn serve(args: ServeArgs, home: Option<&Path>) -> anyhow::Result<()> {
    let paths = Paths::resolve(home)?;
    paths.ensure_dirs()?;
    // 同一数据目录只允许一个实例，否则两个进程会争抢 socket 文件和数据库。
    let _lock = InstanceLock::acquire(&paths.run_dir.join("sujinnd.lock"))?;

    let db = Arc::new(Db::open(&paths.db)?);
    let auth = Arc::new(ServerAuth::new(db.clone()));
    let events = Arc::new(EventLog::new(db.clone()));
    let setting = |key: &str| sujinn_core::settings::effective(&db, key).ok().flatten();
    let bind_text = args
        .bind
        .clone()
        .or_else(|| setting("server.bind"))
        .unwrap_or_else(|| "127.0.0.1".to_string());
    let bind: IpAddr = bind_text.parse().context("invalid --bind")?;
    if !bind.is_loopback() && !args.allow_insecure {
        anyhow::bail!("非 loopback 的明文监听要显式加 --allow-insecure（--bind {bind}）");
    }
    let port = args
        .port
        .or_else(|| setting("server.port").and_then(|port| port.parse().ok()))
        .unwrap_or(8787);
    let public_url = args
        .public_url
        .clone()
        .or_else(|| setting("server.public_url").filter(|url| !url.trim().is_empty()));
    let allowed_origins = if !args.allowed_origin.is_empty() {
        args.allowed_origin.clone()
    } else {
        setting("server.allowed_origins")
            .map(|origins| {
                origins
                    .split(',')
                    .map(str::trim)
                    .filter(|origin| !origin.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    };
    let lead_backend = args
        .lead
        .clone()
        .or_else(|| setting("lead.backend"))
        .unwrap_or_else(|| "dsh".to_string());
    let options = ServerOptions {
        allow_public: args.allow_public,
        public_url,
        allowed_origins,
        allowed_hosts: args.allowed_host.clone(),
    };
    // 审批与权限策略：读类放行、路径限制、命令列表，其余按 approval.policy 决定。
    let approvals = Arc::new(approval::Approvals::new(db.clone(), events.clone()));
    if let Err(error) = approvals.expire_stale_permissions() {
        tracing::warn!("cannot expire stale permission approvals: {error}");
    }
    let decider: Arc<dyn PermissionDecider> =
        Arc::new(policy::PolicyDecider::new(db.clone(), approvals.clone()));
    let mut dsh_impl = DshAdapter::new(paths.run_dir.join("acp"), decider);
    if let Some(provider) = dsh_provider_from_env() {
        tracing::info!(
            provider = %provider.provider,
            model = %provider.model,
            base_url = %provider.base_url,
            "configured a DSH provider from environment"
        );
        dsh_impl = dsh_impl.with_provider(provider);
    }
    // R1 default path: no DSH-native shell/file/web tools. Agents only get
    // the explicitly configured MCP tool surfaces (lead orchestration or
    // worker fixed tools).
    dsh_impl = dsh_impl.with_fixed_tools();
    let dsh: Arc<dyn AgentAdapter> = Arc::new(dsh_impl);
    let stub: Arc<dyn AgentAdapter> = Arc::new(StubAdapter);
    let lead_adapter: Arc<dyn AgentAdapter> = match lead_backend.as_str() {
        "stub" => stub.clone(),
        "dsh" => {
            let status = dsh.detect().await;
            if status.available {
                tracing::info!(version = ?status.version, "lead backend: dsh");
                dsh.clone()
            } else {
                tracing::warn!(
                    reason = ?status.reason,
                    "dsh is not available; the lead falls back to the stub backend"
                );
                stub.clone()
            }
        }
        other => anyhow::bail!("--lead must be dsh or stub (got {other})"),
    };
    let mcp = lead_mcp_config(&paths, auth.agent_token());
    if args.no_unix && mcp.is_some() {
        tracing::warn!(
            "--no-unix: the lead's MCP server connects over the Unix socket and will not work"
        );
    }
    let secrets = Arc::new(Secrets::for_home(&paths.home));
    let memory = Arc::new(Memory::new(&paths, db.clone(), events.clone()));
    let token_broker = tokens::TokenBroker::from_env();
    let lead = lead::Lead::spawn(
        lead_adapter,
        &paths,
        db.clone(),
        events.clone(),
        memory.clone(),
        secrets.clone(),
        mcp,
    );
    if let Some(broker) = &token_broker {
        match broker.mint_lead().await {
            Ok(token) => {
                tracing::info!("minted lead task token");
                lead.set_extra_env("SUJINN_GATEWAY_KEY", token.token);
            }
            Err(error) => {
                tracing::warn!("cannot mint lead task token: {error}");
            }
        }
    }
    approvals.attach_lead(lead.clone());
    let adapters = Arc::new(Adapters::new(vec![stub.clone(), dsh.clone()]));
    let orchestrator = orchestrator::Orchestrator::spawn(
        paths.clone(),
        db.clone(),
        events.clone(),
        adapters,
        lead.clone(),
        memory.clone(),
        approvals.clone(),
        secrets.clone(),
    );
    // 记忆整合的后台检查：是否到 30 条用户消息或空闲 3 小时由 Memory 自己判断。
    let consolidator = memory.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        interval.tick().await;
        loop {
            interval.tick().await;
            consolidator.tick().await;
        }
    });
    let state = Arc::new(AppState::new(
        paths.clone(),
        db,
        events,
        auth.clone(),
        options,
        vec![stub, dsh],
        lead,
        orchestrator,
        memory,
        approvals,
        secrets,
    ));

    let listener = tokio::net::TcpListener::bind(SocketAddr::new(bind, port)).await?;
    let local = listener.local_addr()?;
    state.set_listen(local);

    let socket_path = if args.no_unix {
        None
    } else {
        Some(paths.socket.display().to_string())
    };
    let unix = match &socket_path {
        Some(_) => {
            // 上次异常退出可能留下 socket 文件。实例锁保证此刻没有别的实例在用。
            match std::fs::remove_file(&paths.socket) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            Some(tokio::net::UnixListener::bind(&paths.socket)?)
        }
        None => None,
    };

    let stop = CancellationToken::new();
    let web_dist = args
        .web_dist
        .or_else(|| std::env::var_os("SUJINN_WEB_DIST").map(PathBuf::from))
        .or_else(|| {
            let default = PathBuf::from("web/dist");
            default.is_dir().then_some(default)
        });
    let http_task = tokio::spawn(http::serve(state.clone(), listener, stop.clone(), web_dist));
    let unix_task =
        unix.map(|listener| tokio::spawn(conn::accept_unix(state.clone(), listener, stop.clone())));

    let metadata_path = paths.run_dir.join("sujinnd.json");
    let metadata = RuntimeMetadata {
        pid: std::process::id(),
        socket: socket_path.clone(),
        bind: local.ip().to_string(),
        port: local.port(),
        auth_token: auth.local_token().to_string(),
        started_at: sujinn_core::now_ms(),
        protocol: sujinn_proto::PROTOCOL_VERSION,
        version: env!("CARGO_PKG_VERSION").to_string(),
    };
    write_private_json(&metadata_path, &metadata)?;

    // 监督脚本靠这一行知道服务已就绪。这里不打印令牌。
    println!(
        "{}",
        json!({
            "event": "sujinnd_ready",
            "bind": local.ip().to_string(),
            "port": local.port(),
            "socket": socket_path,
            "protocol": sujinn_proto::PROTOCOL_VERSION,
            "version": env!("CARGO_PKG_VERSION"),
        })
    );

    shutdown_signal().await;
    tracing::info!("shutting down");
    stop.cancel();
    match tokio::time::timeout(Duration::from_secs(5), http_task).await {
        Ok(Ok(Err(error))) => tracing::warn!("http server exited with error: {error}"),
        Ok(Err(error)) => tracing::warn!("http server task failed: {error}"),
        Err(_) => tracing::warn!("http server did not stop within 5s"),
        Ok(Ok(Ok(()))) => {}
    }
    if let Some(task) = unix_task {
        task.abort();
    }
    let _ = std::fs::remove_file(&paths.socket);
    let _ = std::fs::remove_file(&metadata_path);
    Ok(())
}

/// 主 Bot 用的 MCP 服务器：与 sujinnd 同目录的 `sujinn-mcp`，带上数据目录。
///
/// 找不到时主 Bot 就没有编排工具，服务端仍然能聊天；这里只记一条警告。
fn lead_mcp_config(paths: &Paths, agent_token: &str) -> Option<McpServerConfig> {
    let candidate = std::env::var_os("SUJINN_MCP_BIN")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("sujinn-mcp")))
        });
    let command = match candidate {
        // DSH ACP 要求 stdio 命令是绝对路径。
        Some(path) if path.is_file() => std::fs::canonicalize(&path).unwrap_or(path),
        _ => {
            tracing::warn!(
                "sujinn-mcp was not found next to sujinnd; the lead will run without orchestration tools (set SUJINN_MCP_BIN or run `cargo build`)"
            );
            return None;
        }
    };
    let mut env = BTreeMap::new();
    env.insert("SUJINN_HOME".to_string(), paths.home.display().to_string());
    env.insert(
        "SUJINN_SERVER".to_string(),
        format!("unix://{}", paths.socket.display()),
    );
    // 主 Bot 的 MCP 进程只拿受限令牌：只能编排 Bot、任务和子任务。
    env.insert("SUJINN_TOKEN".to_string(), agent_token.to_string());
    Some(McpServerConfig::Stdio {
        name: "sujinn".to_string(),
        command: command.display().to_string(),
        args: vec![],
        env,
    })
}

/// Optional DSH model provider override, injected into each DSH launch patch.
///
/// This is intentionally environment-based for the R1 local-gateway spike;
/// the long-lived API key never goes into the patch, only the env var name.
fn dsh_provider_from_env() -> Option<DshProviderConfig> {
    let base_url = std::env::var("SUJINN_DSH_GATEWAY_URL").ok()?;
    let base_url = base_url.trim().to_string();
    if base_url.is_empty() {
        return None;
    }
    let provider = std::env::var("SUJINN_DSH_GATEWAY_PROVIDER")
        .unwrap_or_else(|_| "sujinn-gateway".to_string());
    let model =
        std::env::var("SUJINN_DSH_GATEWAY_MODEL").unwrap_or_else(|_| "sujinn-dev".to_string());
    let api_key_env = std::env::var("SUJINN_DSH_GATEWAY_API_KEY_ENV")
        .unwrap_or_else(|_| "SUJINN_GATEWAY_KEY".to_string());
    Some(DshProviderConfig {
        provider,
        base_url,
        model,
        api_key_env,
        display_name: None,
    })
}

fn secret(home: Option<&Path>, action: SecretAction) -> anyhow::Result<()> {
    let paths = Paths::resolve(home)?;
    let secrets = Secrets::for_home(&paths.home);
    match action {
        SecretAction::Set { name } => {
            use std::io::Read;
            let mut value = String::new();
            std::io::stdin().read_to_string(&mut value)?;
            secrets.set(&name, &value)?;
            println!("已保存密钥 {name}");
        }
        SecretAction::List => {
            for (name, set, source) in secrets.statuses(None)? {
                println!(
                    "{}  {}  {}",
                    name,
                    if set { "set" } else { "unset" },
                    source
                );
            }
        }
        SecretAction::Status { names } => {
            let names = if names.is_empty() {
                None
            } else {
                Some(names.as_slice())
            };
            for (name, set, source) in secrets.statuses(names)? {
                println!(
                    "{}  {}  {}",
                    name,
                    if set { "set" } else { "unset" },
                    source
                );
            }
        }
        SecretAction::Remove { name } => {
            if secrets.remove(&name)? {
                println!("已删除密钥 {name}");
            } else {
                println!("没有密钥 {name}");
            }
        }
    }
    Ok(())
}

fn admin_store(home: Option<&Path>) -> anyhow::Result<(Paths, AuthStore)> {
    let paths = Paths::resolve(home)?;
    let db = Arc::new(Db::open(&paths.db)?);
    Ok((paths.clone(), AuthStore::new(db)))
}

fn pair(home: Option<&Path>, label: Option<String>, ttl: u64) -> anyhow::Result<()> {
    let (paths, store) = admin_store(home)?;
    let offer = store.create_offer(label.as_deref(), Duration::from_secs(ttl.clamp(60, 3600)))?;
    let host = running_endpoint(&paths).unwrap_or_else(|| "127.0.0.1:8787".to_string());
    let pairing_url = pairing::build_pairing_url(&format!("ws://{host}/rpc"), &offer.ticket);
    let web_url = pairing::build_web_url(&format!("http://{host}"), &pairing_url);
    println!("配对链接（{} 分钟内有效）：\n  {pairing_url}", ttl / 60);
    println!("浏览器入口：\n  {web_url}");
    Ok(())
}

fn devices(home: Option<&Path>) -> anyhow::Result<()> {
    let (_, store) = admin_store(home)?;
    for device in store.list_devices()? {
        let state = if device.revoked_at.is_some() {
            "revoked"
        } else if device.last_seen_at.is_none() {
            "pending"
        } else {
            "active"
        };
        println!(
            "{}  {:<8}  {}",
            device.id,
            state,
            device.label.as_deref().unwrap_or("-")
        );
    }
    Ok(())
}

fn revoke(home: Option<&Path>, device_id: &str) -> anyhow::Result<()> {
    let (_, store) = admin_store(home)?;
    if store.revoke_device(device_id)? {
        println!("已撤销 {device_id}。它已打开的连接会在下一次请求时被拒。");
    } else {
        println!("没有找到未撤销的设备 {device_id}");
    }
    Ok(())
}

/// 正在运行的服务端的 `host:port`，取自 `run/sujinnd.json`。
fn running_endpoint(paths: &Paths) -> Option<String> {
    let raw = std::fs::read_to_string(paths.run_dir.join("sujinnd.json")).ok()?;
    let metadata: RuntimeMetadata = serde_json::from_str(&raw).ok()?;
    let bind: IpAddr = metadata.bind.parse().ok()?;
    let host = if bind.is_loopback() || bind.is_unspecified() {
        "127.0.0.1".to_string()
    } else {
        bind.to_string()
    };
    Some(format!("{host}:{}", metadata.port))
}

fn write_private_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    let data = serde_json::to_vec_pretty(value)?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    std::io::Write::write_all(&mut file, &data)?;
    Ok(())
}

fn doctor(home: Option<&Path>) -> anyhow::Result<()> {
    let paths = Paths::resolve(home)?;
    println!("sujinnd {}", env!("CARGO_PKG_VERSION"));
    println!("home: {}", paths.home.display());
    for (name, args) in [("git", vec!["--version"]), ("dsh", vec!["--version"])] {
        match std::process::Command::new(name).args(args).output() {
            Ok(output) if output.status.success() => {
                let version = String::from_utf8_lossy(&output.stdout);
                println!("{name}: {}", version.trim());
            }
            Ok(output) => println!("{name}: exited with {}", output.status),
            Err(_) => println!("{name}: not found"),
        }
    }
    match Db::open(&paths.db) {
        Ok(db) => println!("db: ok (schema {})", db.schema_version()?),
        Err(error) => println!("db: {error}"),
    }
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => tracing::warn!("cannot listen for SIGTERM: {error}"),
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}
