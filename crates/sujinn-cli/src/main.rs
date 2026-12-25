use std::io::Write;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use sujinn_proto::methods::*;
use sujinn_proto::pairing;
use tokio::io::{AsyncBufReadExt, BufReader};

use sujinn_client::config;
use sujinn_client::{Client, Inbound};

#[derive(Parser)]
#[command(name = "sujinn", version, about = "sujinn 客户端")]
struct Cli {
    /// 服务端地址：unix:///path 或 ws://host:port/rpc
    #[arg(long, global = true)]
    server: Option<String>,
    /// 设备令牌或运行时令牌
    #[arg(long, global = true)]
    token: Option<String>,
    /// 输出原始 JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// 查看服务端状态
    Status,
    /// 订阅并打印事件，每行一条 JSON
    Watch {
        /// 只看这些事件种类，逗号分隔
        #[arg(long)]
        kinds: Option<String>,
        /// 从这条事件序号之后开始补发
        #[arg(long)]
        since: Option<i64>,
    },
    /// 发送一条消息
    Send { text: String },
    /// 查看聊天记录
    History {
        #[arg(long, default_value_t = 20)]
        limit: u32,
    },
    /// 查看和管理任务
    Tasks {
        #[command(subcommand)]
        action: TasksAction,
    },
    /// 查看和配置项目（git 仓库或普通文件夹）
    Projects {
        #[command(subcommand)]
        action: ProjectsAction,
    },
    /// 查看和管理六层长期记忆
    Memory {
        #[command(subcommand)]
        action: MemoryAction,
    },
    /// 查看和修改设置
    Settings {
        #[command(subcommand)]
        action: SettingsAction,
    },
    /// 查看和处理审批
    Approvals {
        #[command(subcommand)]
        action: ApprovalsAction,
    },
    /// 查看审计记录
    Audit {
        #[command(subcommand)]
        action: AuditAction,
    },
    /// 查看密钥是否已设置（不返回值）
    Secrets { names: Vec<String> },
    /// 交互式聊天，输入 /exit 退出
    Chat,
    /// 用配对链接换取设备令牌并保存
    Pair {
        /// 配对链接（sujinn://pair?...）或浏览器链接（.../#pair=...）
        link: String,
        /// 设备标签
        #[arg(long)]
        label: Option<String>,
    },
    /// 列出已配对设备（仅本机）
    Devices,
    /// 撤销设备
    Revoke { device_id: String },
}

#[derive(Subcommand)]
enum TasksAction {
    /// 列出最近的任务
    List,
    /// 查看一个任务和它的子任务
    Get { task_id: String },
    /// 暂停任务：停止派发，运行中的 worker 会被取消
    Pause { task_id: String },
    /// 恢复暂停的任务（或被中断的子任务）；被中断的子任务会自动重试一次
    Resume { task_id: String },
    /// 取消任务
    Cancel { task_id: String },
    /// 查看隔离分支相对 base 的改动
    Diff { task_id: String },
    /// 处理任务分支：--action merge、keep 或 discard
    Merge {
        task_id: String,
        #[arg(long)]
        action: String,
    },
}

#[derive(Subcommand)]
enum ProjectsAction {
    /// 列出已登记的项目
    List,
    /// 登记一个项目
    Add {
        path: String,
        #[arg(long)]
        name: Option<String>,
    },
    /// 配置项目（base_ref、shared_dirs、copy_files）
    Configure {
        project_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        base_ref: Option<String>,
        #[arg(long = "shared-dir")]
        shared_dirs: Vec<String>,
        #[arg(long = "copy-file")]
        copy_files: Vec<String>,
        #[arg(long)]
        clear_shared_dirs: bool,
        #[arg(long)]
        clear_copy_files: bool,
    },
}

#[derive(Subcommand)]
enum SettingsAction {
    /// 列出设置（生效值和默认值）
    List {
        /// 按键前缀过滤，例如 memory.
        #[arg(long)]
        prefix: Option<String>,
    },
    /// 查看指定键
    Get { keys: Vec<String> },
    /// 修改设置；省略 value 表示恢复默认
    Set { key: String, value: Option<String> },
}

#[derive(Subcommand)]
enum AuditAction {
    /// 列出最近的审计记录
    List {
        #[arg(long)]
        action: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
}

#[derive(Subcommand)]
enum ApprovalsAction {
    /// 列出审批
    List {
        #[arg(long)]
        status: Option<String>,
        #[arg(long = "task")]
        task_id: Option<String>,
    },
    /// 记录用户的决定：approve 或 reject
    Resolve {
        approval_id: String,
        /// approve 或 reject
        decision: String,
        #[arg(long)]
        reason: Option<String>,
    },
}

#[derive(Subcommand)]
enum MemoryAction {
    /// 列出记忆和各层统计
    List {
        /// all、semantic、lessons、episodic、preferences、projects、history
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: u32,
    },
    /// 按主题检索记忆
    Recall {
        query: String,
        #[arg(long)]
        limit: Option<u32>,
    },
    /// 写入一条语义事实（pref.*、project.*、user.*）
    Write {
        key: String,
        value: String,
        #[arg(long)]
        confidence: Option<f64>,
    },
    /// 添加一条教训
    Lesson {
        rule: String,
        #[arg(long)]
        negative: Option<String>,
        #[arg(long)]
        category: Option<String>,
    },
    /// 遗忘记忆
    Forget {
        #[arg(long)]
        key: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        query: Option<String>,
    },
    /// 手动触发整合（auto、messages 或 idle）
    Consolidate {
        #[arg(long)]
        mode: Option<String>,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let server = cli.server.as_deref();
    let token = cli.token.as_deref();
    match cli.command {
        Command::Pair { link, label } => pair(&link, label).await,
        Command::Watch { kinds, since } => {
            let mut client = Client::connect(server, token).await?;
            watch(&mut client, kinds, since).await
        }
        Command::Status => {
            let mut client = Client::connect(server, token).await?;
            status(&mut client, cli.json).await
        }
        Command::Send { text } => {
            let mut client = Client::connect(server, token).await?;
            send(&mut client, &text, cli.json).await
        }
        Command::History { limit } => {
            let mut client = Client::connect(server, token).await?;
            history(&mut client, limit, cli.json).await
        }
        Command::Tasks { action } => {
            let mut client = Client::connect(server, token).await?;
            tasks(&mut client, action, cli.json).await
        }
        Command::Projects { action } => {
            let mut client = Client::connect(server, token).await?;
            projects(&mut client, action, cli.json).await
        }
        Command::Memory { action } => {
            let mut client = Client::connect(server, token).await?;
            memory(&mut client, action, cli.json).await
        }
        Command::Settings { action } => {
            let mut client = Client::connect(server, token).await?;
            settings_cli(&mut client, action, cli.json).await
        }
        Command::Approvals { action } => {
            let mut client = Client::connect(server, token).await?;
            approvals_cli(&mut client, action, cli.json).await
        }
        Command::Audit { action } => {
            let mut client = Client::connect(server, token).await?;
            let AuditAction::List { action, limit } = action;
            audit_cli(&mut client, action, limit, cli.json).await
        }
        Command::Secrets { names } => {
            let mut client = Client::connect(server, token).await?;
            secrets_cli(&mut client, names, cli.json).await
        }
        Command::Chat => {
            let mut client = Client::connect(server, token).await?;
            chat(&mut client).await
        }
        Command::Devices => {
            let mut client = Client::connect(server, token).await?;
            devices(&mut client, cli.json).await
        }
        Command::Revoke { device_id } => {
            let mut client = Client::connect(server, token).await?;
            client
                .request(AUTH_REVOKE_DEVICE, json!({ "device_id": device_id }))
                .await?;
            println!("已撤销 {device_id}");
            Ok(())
        }
    }
}

async fn status(client: &mut Client, raw: bool) -> Result<()> {
    let value = client.request(STATUS_GET, Value::Null).await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let status: StatusGetResult = serde_json::from_value(value)?;
    let server = client.hello_ok();
    println!(
        "server: {} {}  protocol {}  up {}s",
        server.server.name, server.server.version, status.protocol, status.uptime_secs
    );
    println!("identity: {}", server.principal);
    println!("home: {}", status.home);
    println!("lead: {}", status.lead);
    for backend in &status.backends {
        if backend.available {
            match &backend.version {
                Some(version) => println!("backend: {} {version}", backend.id),
                None => println!("backend: {}", backend.id),
            }
        } else {
            println!(
                "backend: {} unavailable ({})",
                backend.id,
                backend.reason.as_deref().unwrap_or("no reason")
            );
        }
    }
    println!(
        "messages: {}  last event: {}",
        status.messages, status.last_event_id
    );
    Ok(())
}

async fn watch(client: &mut Client, kinds: Option<String>, mut since: Option<i64>) -> Result<()> {
    let kinds = kinds.map(|list| {
        list.split(',')
            .map(str::trim)
            .filter(|kind| !kind.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>()
    });
    loop {
        let params = EventsSubscribeParams {
            since,
            kinds: kinds.clone(),
        };
        let subscription: EventsSubscribeResult = match client
            .request(EVENTS_SUBSCRIBE, serde_json::to_value(params)?)
            .await
        {
            Ok(value) => serde_json::from_value(value)?,
            // 游标比日志新或缺口太大：按服务端给的末尾重新订阅。
            Err(error) if error.code() == Some("resync_required") => {
                since = error
                    .data()
                    .and_then(|data| data.get("last_event_id"))
                    .and_then(Value::as_i64);
                eprintln!("resync required; restarting from {since:?}");
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        eprintln!("subscribed: {}", subscription.subscription_id);
        loop {
            match client.next().await {
                Some(Inbound::Event(event)) => println!("{}", serde_json::to_string(&event)?),
                Some(Inbound::Resync(resync)) => {
                    eprintln!("resync: {} (from {})", resync.reason, resync.from);
                    since = Some(resync.from);
                    break;
                }
                None => {
                    eprintln!("connection closed");
                    return Ok(());
                }
            }
        }
    }
}

async fn send(client: &mut Client, text: &str, raw: bool) -> Result<()> {
    if raw {
        let idem = uuid::Uuid::new_v4().to_string();
        let value = client
            .request_with(CHAT_SEND, json!({ "text": text }), Some(idem))
            .await?;
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    match send_and_wait(client, text).await? {
        Some(reply) => println!("{reply}"),
        None => println!("（主 Bot 这一轮没有回复）"),
    }
    Ok(())
}

/// 发一条消息并等主 Bot 这一轮结束。返回主 Bot 的回复文本。
///
/// 先订阅再发送，保证不漏事件。一轮可能出错：出错时返回 `Err`，错误信息来自主 Bot 后端。
async fn send_and_wait(client: &mut Client, text: &str) -> Result<Option<String>> {
    let subscription: EventsSubscribeResult = serde_json::from_value(
        client
            .request(
                EVENTS_SUBSCRIBE,
                json!({ "kinds": [KIND_LEAD_TURN_END, KIND_CHAT_LEAD_MESSAGE] }),
            )
            .await?,
    )?;
    let idem = uuid::Uuid::new_v4().to_string();
    client
        .request_with(CHAT_SEND, json!({ "text": text }), Some(idem))
        .await?;

    let mut reply = None;
    let outcome = loop {
        match tokio::time::timeout(Duration::from_secs(600), client.next()).await {
            Ok(Some(Inbound::Event(event))) if event.k == KIND_CHAT_LEAD_MESSAGE => {
                if let Some(message) = event.d.get("message")
                    && let Ok(message) =
                        serde_json::from_value::<sujinn_proto::methods::Message>(message.clone())
                {
                    reply = Some(message.content);
                }
            }
            Ok(Some(Inbound::Event(event))) if event.k == KIND_LEAD_TURN_END => {
                break event;
            }
            Ok(Some(_)) => continue,
            Ok(None) => bail!("connection closed while waiting for the lead to reply"),
            Err(_) => bail!("the lead did not finish within 10 minutes"),
        }
    };
    let _ = client
        .request(
            EVENTS_UNSUBSCRIBE,
            json!({ "subscription_id": subscription.subscription_id }),
        )
        .await;
    if outcome.d.get("ok").and_then(Value::as_bool) == Some(false) {
        let error = outcome
            .d
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("unknown error");
        bail!("the lead failed: {error}");
    }
    Ok(reply)
}

async fn history(client: &mut Client, limit: u32, raw: bool) -> Result<()> {
    let value = client
        .request(CHAT_HISTORY, json!({ "limit": limit }))
        .await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let result: ChatHistoryResult = serde_json::from_value(value)?;
    for message in result.messages {
        println!("[{}] {}", message.role, message.content);
    }
    Ok(())
}

async fn chat(client: &mut Client) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        print!("> ");
        std::io::stdout().flush().ok();
        let Some(line) = lines.next_line().await? else {
            break;
        };
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line == "/exit" || line == "/quit" {
            break;
        }
        match send_and_wait(client, line).await {
            Ok(Some(reply)) => println!("{reply}"),
            Ok(None) => println!("（主 Bot 这一轮没有回复）"),
            Err(error) => println!("错误：{error}"),
        }
    }
    Ok(())
}

async fn tasks(client: &mut Client, action: TasksAction, raw: bool) -> Result<()> {
    let (method, params) = match action {
        TasksAction::List => (TASKS_LIST, Value::Null),
        TasksAction::Get { task_id } => (TASKS_GET, json!({ "task_id": task_id })),
        TasksAction::Pause { task_id } => (TASKS_PAUSE, json!({ "task_id": task_id })),
        TasksAction::Resume { task_id } => (TASKS_RESUME, json!({ "task_id": task_id })),
        TasksAction::Cancel { task_id } => (TASKS_CANCEL, json!({ "task_id": task_id })),
        TasksAction::Diff { task_id } => (TASKS_DIFF, json!({ "task_id": task_id })),
        TasksAction::Merge { task_id, action } => {
            (TASKS_MERGE, json!({ "task_id": task_id, "action": action }))
        }
    };
    let value = client.request(method, params).await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if method == TASKS_LIST {
        let result: TaskListResult = serde_json::from_value(value)?;
        for task in result.tasks {
            println!(
                "{}  {:<9}  {:<8}  {}",
                task.id,
                task.status,
                task.complexity.as_deref().unwrap_or("-"),
                task.title
            );
        }
        return Ok(());
    }
    if method == TASKS_DIFF {
        let diff: TaskDiffResult = serde_json::from_value(value)?;
        print_diff(&diff);
        return Ok(());
    }
    if method == TASKS_MERGE {
        let merged: TaskMergeResult = serde_json::from_value(value)?;
        if let Some(message) = &merged.message {
            println!("{message}");
        }
        print_task(&TaskDetail {
            task: merged.task,
            subtasks: merged.subtasks,
        });
        return Ok(());
    }
    let detail: TaskDetail = serde_json::from_value(value)?;
    print_task(&detail);
    Ok(())
}

async fn projects(client: &mut Client, action: ProjectsAction, raw: bool) -> Result<()> {
    let value = match action {
        ProjectsAction::List => client.request(PROJECTS_LIST, Value::Null).await?,
        ProjectsAction::Add { path, name } => {
            let mut params = json!({ "path": path });
            if let Some(name) = name {
                params["name"] = Value::String(name);
            }
            client.request(PROJECTS_ADD, params).await?
        }
        ProjectsAction::Configure {
            project_id,
            name,
            base_ref,
            shared_dirs,
            copy_files,
            clear_shared_dirs,
            clear_copy_files,
        } => {
            if clear_shared_dirs && !shared_dirs.is_empty() {
                bail!("use either --shared-dir or --clear-shared-dirs");
            }
            if clear_copy_files && !copy_files.is_empty() {
                bail!("use either --copy-file or --clear-copy-files");
            }
            let mut params = serde_json::Map::new();
            params.insert("project_id".into(), Value::String(project_id));
            if let Some(name) = name {
                params.insert("name".into(), Value::String(name));
            }
            if let Some(base_ref) = base_ref {
                params.insert("base_ref".into(), Value::String(base_ref));
            }
            if clear_shared_dirs || !shared_dirs.is_empty() {
                params.insert("shared_dirs".into(), json!(shared_dirs));
            }
            if clear_copy_files || !copy_files.is_empty() {
                params.insert("copy_files".into(), json!(copy_files));
            }
            client
                .request(PROJECTS_CONFIGURE, Value::Object(params))
                .await?
        }
    };
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if value.get("projects").is_some() {
        let listed: ProjectListResult = serde_json::from_value(value)?;
        for project in listed.projects {
            println!(
                "{}  {:<6}  {}  {}",
                project.id, project.kind, project.name, project.path
            );
            if project.base_ref.is_some()
                || !project.shared_dirs.is_empty()
                || !project.copy_files.is_empty()
            {
                println!(
                    "    base_ref={} shared_dirs={} copy_files={}",
                    project.base_ref.as_deref().unwrap_or("-"),
                    project.shared_dirs.join(","),
                    project.copy_files.join(",")
                );
            }
        }
    } else {
        let result: ProjectResult = serde_json::from_value(value)?;
        println!(
            "{}  {:<6}  {}  {}",
            result.project.id, result.project.kind, result.project.name, result.project.path
        );
    }
    Ok(())
}

fn print_diff(diff: &TaskDiffResult) {
    println!("task: {}", diff.task_id);
    if let Some(branch) = &diff.branch {
        println!(
            "branch: {}{}{}",
            branch,
            diff.base_ref
                .as_deref()
                .map(|base| format!("  base={base}"))
                .unwrap_or_default(),
            diff.head
                .as_deref()
                .map(|head| format!("  head={}", &head[..head.len().min(8)]))
                .unwrap_or_default()
        );
    }
    if !diff.diff_stat.is_empty() {
        println!("{}", diff.diff_stat);
    }
    if !diff.commits.is_empty() {
        println!("commits:");
        for commit in &diff.commits {
            println!(
                "  {}  {}  {}",
                &commit.hash[..commit.hash.len().min(8)],
                commit.author,
                commit.subject
            );
        }
    }
    if diff.files.is_empty() {
        println!("no file changes");
    } else {
        for file in &diff.files {
            if file.binary {
                println!("  {}  binary", file.path);
            } else {
                println!("  {}  +{} -{}", file.path, file.additions, file.deletions);
            }
        }
    }
}

fn print_task(detail: &TaskDetail) {
    println!(
        "{}  {}  {}",
        detail.task.id, detail.task.status, detail.task.title
    );
    println!("cwd: {}", detail.task.cwd);
    if let Some(branch) = &detail.task.branch {
        println!(
            "branch: {}{}{}",
            branch,
            detail
                .task
                .base_branch
                .as_deref()
                .map(|base| format!("  base={base}"))
                .unwrap_or_default(),
            detail
                .task
                .worktree_path
                .as_deref()
                .map(|path| format!("  worktree={path}"))
                .unwrap_or_default()
        );
    }
    if let Some(error) = &detail.task.merge_error {
        println!("merge error: {error}");
    }
    if let Some(spec) = &detail.task.spec {
        println!("spec:\n{spec}");
    }
    for subtask in &detail.subtasks {
        println!(
            "  [{}] {}  {}  {}  bot={}",
            subtask.idx, subtask.id, subtask.status, subtask.kind, subtask.bot_id
        );
        println!("      {}：{}", subtask.title, subtask.description);
        if let Some(note) = &subtask.note {
            println!("      备注：{note}");
        }
        if let Some(error) = &subtask.last_error {
            println!("      最近错误：{error}");
        }
        if let Some(result) = &subtask.result {
            let short: String = result.chars().take(300).collect();
            println!("      结果：{short}");
        }
    }
}

async fn settings_cli(client: &mut Client, action: SettingsAction, raw: bool) -> Result<()> {
    match action {
        SettingsAction::List { prefix } => {
            let value = client
                .request(SETTINGS_GET, json!({ "prefix": prefix }))
                .await?;
            if raw {
                println!("{}", serde_json::to_string_pretty(&value)?);
                return Ok(());
            }
            let result: SettingsGetResult = serde_json::from_value(value)?;
            for item in result.settings {
                let edited = if item.updated_by.is_some() { "*" } else { " " };
                println!(
                    "{edited} {} = {}  (默认 {})",
                    item.key,
                    item.value,
                    item.default.unwrap_or_default()
                );
            }
        }
        SettingsAction::Get { keys } => {
            let value = client
                .request(SETTINGS_GET, json!({ "keys": keys }))
                .await?;
            println!("{}", serde_json::to_string_pretty(&value)?);
        }
        SettingsAction::Set { key, value } => {
            let response = client
                .request(SETTINGS_SET, json!({ "key": key, "value": value }))
                .await?;
            if raw {
                println!("{}", serde_json::to_string_pretty(&response)?);
                return Ok(());
            }
            let result: SettingsSetResult = serde_json::from_value(response)?;
            println!("{} = {}", result.key, result.value.unwrap_or_default());
        }
    }
    Ok(())
}

async fn approvals_cli(client: &mut Client, action: ApprovalsAction, raw: bool) -> Result<()> {
    match action {
        ApprovalsAction::List { status, task_id } => {
            let value = client
                .request(
                    APPROVALS_LIST,
                    json!({ "status": status, "task_id": task_id }),
                )
                .await?;
            if raw {
                println!("{}", serde_json::to_string_pretty(&value)?);
                return Ok(());
            }
            let result: ApprovalListResult = serde_json::from_value(value)?;
            for approval in result.approvals {
                println!(
                    "{}  {:<10}  {:<12}  {}{}",
                    approval.id,
                    approval.status,
                    approval.kind,
                    approval.title,
                    approval
                        .task_id
                        .map(|task| format!("  task={task}"))
                        .unwrap_or_default()
                );
                if let Some(detail) = &approval.detail {
                    let short: String = detail.chars().take(300).collect();
                    println!("    {short}");
                }
            }
        }
        ApprovalsAction::Resolve {
            approval_id,
            decision,
            reason,
        } => {
            let approved = match decision.trim().to_lowercase().as_str() {
                "approve" | "approved" | "yes" | "ok" => true,
                "reject" | "rejected" | "no" => false,
                other => bail!("decision must be approve or reject (got {other})"),
            };
            let value = client
                .request(
                    APPROVALS_RESOLVE,
                    json!({ "approval_id": approval_id, "approved": approved, "reason": reason }),
                )
                .await?;
            if raw {
                println!("{}", serde_json::to_string_pretty(&value)?);
                return Ok(());
            }
            let result: ApprovalResolveResult = serde_json::from_value(value)?;
            println!("{}: {}", result.approval.id, result.approval.status);
        }
    }
    Ok(())
}

async fn audit_cli(
    client: &mut Client,
    action: Option<String>,
    limit: u32,
    raw: bool,
) -> Result<()> {
    let value = client
        .request(AUDIT_LIST, json!({ "action": action, "limit": limit }))
        .await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let result: AuditListResult = serde_json::from_value(value)?;
    for entry in result.entries {
        println!(
            "{}  {}  {}  {}  {}",
            entry.id,
            entry.ts,
            entry.actor,
            entry.action,
            entry.target.unwrap_or_default()
        );
    }
    Ok(())
}

async fn secrets_cli(client: &mut Client, names: Vec<String>, raw: bool) -> Result<()> {
    let names = if names.is_empty() { None } else { Some(names) };
    let value = client
        .request(SECRETS_STATUS, json!({ "names": names }))
        .await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let result: SecretsStatusResult = serde_json::from_value(value)?;
    for secret in result.secrets {
        println!(
            "{}  {}  {}",
            secret.name,
            if secret.set { "set" } else { "unset" },
            secret.source
        );
    }
    Ok(())
}

async fn memory(client: &mut Client, action: MemoryAction, raw: bool) -> Result<()> {
    let (method, params) = match action {
        MemoryAction::List { kind, limit } => {
            (MEMORY_LIST, json!({ "kind": kind, "limit": limit }))
        }
        MemoryAction::Recall { query, limit } => {
            (MEMORY_RECALL, json!({ "query": query, "limit": limit }))
        }
        MemoryAction::Write {
            key,
            value,
            confidence,
        } => {
            let value: Value = serde_json::from_str(&value).unwrap_or(Value::String(value));
            (
                MEMORY_WRITE,
                json!({ "key": key, "value": value, "confidence": confidence }),
            )
        }
        MemoryAction::Lesson {
            rule,
            negative,
            category,
        } => (
            MEMORY_LESSONS_ADD,
            json!({ "rule": rule, "negative": negative, "category": category }),
        ),
        MemoryAction::Forget { key, id, query } => (
            MEMORY_FORGET,
            json!({ "key": key, "id": id, "query": query }),
        ),
        MemoryAction::Consolidate { mode } => (MEMORY_CONSOLIDATE, json!({ "mode": mode })),
    };
    let value = client.request(method, params).await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    match method {
        MEMORY_LIST => {
            let result: MemoryListResult = serde_json::from_value(value)?;
            let stats = &result.stats;
            println!(
                "semantic {}  lessons {}  episodic {}  history days {}  pending {}",
                stats.semantic_count,
                stats.lesson_count,
                stats.episodic_count,
                stats.history_days,
                stats.pending_user_messages
            );
            if let Some(preferences) = &result.preferences {
                println!("\n[preferences]\n{preferences}");
            }
            if let Some(projects) = &result.projects {
                println!("\n[projects]\n{projects}");
            }
            if let Some(history) = &result.history
                && !history.is_empty()
            {
                println!("\n[history]\n{history}");
            }
            for record in &result.semantic {
                println!("semantic  {} = {}", record.key, record.value);
            }
            for lesson in &result.lessons {
                print!("lesson    {}  [{}]", lesson.key, lesson.category);
                if let Some(negative) = &lesson.negative {
                    print!("  NOT: {negative}");
                }
                println!("\n          {}", lesson.rule);
            }
            for episode in &result.episodic {
                let short: String = episode.text.chars().take(200).collect();
                println!(
                    "episodic  {}  importance={:.2}  {}",
                    episode.id, episode.importance, short
                );
            }
        }
        MEMORY_RECALL => {
            let result: MemoryRecallResult = serde_json::from_value(value)?;
            println!("{}", result.prompt);
        }
        MEMORY_WRITE => {
            let result: MemoryWriteResult = serde_json::from_value(value)?;
            println!("{}: {}", result.status, result.key);
            if let Some(reason) = &result.reason {
                println!("  {reason}");
            }
        }
        MEMORY_LESSONS_ADD => {
            let result: MemoryLessonResult = serde_json::from_value(value)?;
            println!("{}: {}", result.status, result.lesson.key);
            if let Some(reason) = &result.reason {
                println!("  {reason}");
            }
        }
        MEMORY_FORGET => {
            let result: MemoryForgetResult = serde_json::from_value(value)?;
            println!("forgot {} item(s)", result.count);
            for item in &result.forgotten {
                println!("  {item}");
            }
        }
        MEMORY_CONSOLIDATE => {
            let result: MemoryConsolidateResult = serde_json::from_value(value)?;
            println!(
                "{}: ran={} semantic={} episodic={} lessons={}",
                result.mode,
                result.ran,
                result.semantic_written,
                result.episodic_written,
                result.lessons_written
            );
            if let Some(reason) = &result.reason {
                println!("  {reason}");
            }
            if let Some(entry) = &result.history_entry {
                println!("  history: {entry}");
            }
        }
        _ => {}
    }
    Ok(())
}

async fn pair(link: &str, label: Option<String>) -> Result<()> {
    let target = pairing::parse_pairing_url(link)
        .or_else(|| pairing::parse_web_url(link))
        .ok_or_else(|| anyhow!("not a pairing link: {link}"))?;
    // 客户端自己生成设备令牌；服务端只存它的哈希。
    let device_token = format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );

    let device_id = {
        // 先用票据登录并换票。
        let mut client = Client::connect(Some(&target.endpoint), Some(&target.ticket)).await?;
        if client.hello_ok().principal != "ticket" {
            bail!("the link is not a pairing ticket");
        }
        let value = client
            .request(
                PAIRING_EXCHANGE_TICKET,
                json!({
                    "ticket": target.ticket,
                    "device_token": device_token,
                    "label": label,
                }),
            )
            .await?;
        let exchanged: PairingExchangeTicketResult = serde_json::from_value(value)?;
        exchanged.device_id
    };

    // 再用设备令牌登录。这一次登录让票据作废。
    let mut client = Client::connect(Some(&target.endpoint), Some(&device_token)).await?;
    let whoami: AuthWhoamiResult =
        serde_json::from_value(client.request(AUTH_WHOAMI, Value::Null).await?)?;
    if whoami.principal != "device" {
        bail!("the server did not accept the device token");
    }
    config::upsert(&target.endpoint, &device_token, label)?;
    println!("已配对：设备 {device_id} → {}", target.endpoint);
    Ok(())
}

async fn devices(client: &mut Client, raw: bool) -> Result<()> {
    let value = client.request(AUTH_LIST_DEVICES, Value::Null).await?;
    if raw {
        println!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    let result: AuthListDevicesResult = serde_json::from_value(value)?;
    for device in result.devices {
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
