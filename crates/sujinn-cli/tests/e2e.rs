//! 命令行端到端测试：`sujinn` 驱动真实的 `sujinnd`。

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};
use sujinn_client::Client;
use sujinn_proto::methods::{BOTS_CREATE, BotResult, SETTINGS_SET, TASKS_CREATE, TaskCreateResult};

/// 从测试可执行文件的位置向上找 `sujinnd`。单独跑这个包的测试时先把它编出来。
fn find_sujinnd() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    while let Some(candidate) = dir {
        let path = candidate.join("sujinnd");
        if path.is_file() {
            return Some(path);
        }
        dir = candidate.parent();
    }
    None
}

fn sujinnd_path() -> PathBuf {
    if let Some(path) = find_sujinnd() {
        return path;
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(["build", "-q", "-p", "sujinn-server"])
        .status()
        .unwrap();
    assert!(status.success(), "failed to build sujinnd");
    find_sujinnd().unwrap_or_else(|| {
        panic!(
            "sujinnd not found above {:?}",
            std::env::current_exe().unwrap()
        )
    })
}

struct Server {
    child: Child,
    home: tempfile::TempDir,
    port: u16,
}

impl Server {
    fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut child = Command::new(sujinnd_path())
            .args([
                "serve",
                "--home",
                home.path().to_str().unwrap(),
                "--port",
                "0",
                "--lead",
                "stub",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let ready: Value = serde_json::from_str(&line).unwrap();
        Self {
            child,
            home,
            port: ready["port"].as_u64().unwrap() as u16,
        }
    }

    fn endpoint(&self) -> String {
        format!("ws://127.0.0.1:{}/rpc", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn sujinn(home: &Path, config: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_sujinn"))
        .args(args)
        .env("SUJINN_HOME", home)
        .env("SUJINN_CLIENT_CONFIG", config)
        .env_remove("SUJINN_SERVER")
        .env_remove("SUJINN_TOKEN")
        .output()
        .unwrap()
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn status_send_and_history_over_the_local_socket() {
    let server = Server::start();
    let home = server.home.path();
    let config = home.join("client.json");

    let status = sujinn(home, &config, &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    let status_out = stdout(&status);
    assert!(status_out.contains("identity: local"), "{status_out}");
    assert!(status_out.contains("lead: stub"), "{status_out}");
    assert!(status_out.contains("messages: 0"), "{status_out}");

    let send = sujinn(home, &config, &["send", "你好"]);
    assert!(send.status.success(), "{}", stderr(&send));
    assert!(stdout(&send).contains("你好"));

    let history = sujinn(home, &config, &["history"]);
    let history_out = stdout(&history);
    assert!(history_out.contains("[user] 你好"), "{history_out}");
    assert!(
        history_out.contains("[lead] （stub）") && history_out.contains("你好"),
        "{history_out}"
    );

    let json_status = sujinn(home, &config, &["--json", "status"]);
    let parsed: Value = serde_json::from_slice(&json_status.stdout).unwrap();
    assert_eq!(parsed["messages"], 2);
    assert_eq!(parsed["protocol"], 1);
}

#[test]
fn pairing_stores_a_device_token_that_works_over_websocket() {
    let server = Server::start();
    let home = server.home.path();
    let config = home.join("client.json");

    // 服务端生成配对链接。
    let pair = Command::new(sujinnd_path())
        .args(["pair", "--home", home.to_str().unwrap()])
        .env_remove("SUJINN_HOME")
        .output()
        .unwrap();
    assert!(pair.status.success(), "{}", stderr(&pair));
    let link = stdout(&pair)
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("sujinn://pair?"))
        .expect("no pairing link in the output")
        .to_string();

    // 客户端换票并保存。
    let paired = sujinn(home, &config, &["pair", &link, "--label", "laptop"]);
    assert!(paired.status.success(), "{}", stderr(&paired));
    assert!(stdout(&paired).contains("已配对"), "{}", stdout(&paired));
    assert!(config.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // 不带参数时用配置里的默认服务端和设备令牌，走 WebSocket。
    let status = sujinn(home, &config, &["status"]);
    assert!(status.status.success(), "{}", stderr(&status));
    assert!(
        stdout(&status).contains("identity: device"),
        "{}",
        stdout(&status)
    );

    let endpoint = server.endpoint();
    let send = sujinn(home, &config, &["--server", &endpoint, "send", "远程消息"]);
    assert!(send.status.success(), "{}", stderr(&send));
    assert!(stdout(&send).contains("远程消息"));

    // 设备不能列出设备，也不能生成配对链接。
    let devices = sujinn(home, &config, &["--server", &endpoint, "devices"]);
    assert!(!devices.status.success());
    assert!(
        stderr(&devices).contains("forbidden"),
        "{}",
        stderr(&devices)
    );

    // 本机连接仍可列出设备。
    let local = sujinn(
        home,
        &config,
        &[
            "--server",
            &format!("unix://{}", home.join("run/sujinnd.sock").display()),
            "devices",
        ],
    );
    assert!(local.status.success(), "{}", stderr(&local));
    let local_out = stdout(&local);
    assert!(
        local_out.contains("active") && local_out.contains("laptop"),
        "{local_out}"
    );

    // 无效令牌被拒。
    let bad = sujinn(
        home,
        &config,
        &["--server", &endpoint, "--token", "deadbeef", "status"],
    );
    assert!(!bad.status.success());
    assert!(stderr(&bad).contains("unauthorized"), "{}", stderr(&bad));
}

#[test]
fn reports_a_missing_server() {
    let home = tempfile::tempdir().unwrap();
    let output = sujinn(
        home.path(),
        &home.path().join("client.json"),
        &[
            "--server",
            "unix:///nonexistent/sujinnd.sock",
            "--token",
            "whatever",
            "status",
        ],
    );
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("cannot connect"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn reports_a_missing_token() {
    let server = Server::start();
    let home = server.home.path();
    let output = sujinn(
        home,
        &home.join("client.json"),
        &["--server", &server.endpoint(), "status"],
    );
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("sujinn pair"),
        "{}",
        stderr(&output)
    );
}

#[tokio::test]
async fn tasks_commands_list_show_pause_and_cancel() {
    let server = Server::start();
    let home = server.home.path();
    let config = home.join("client.json");
    let metadata: Value =
        serde_json::from_str(&std::fs::read_to_string(home.join("run/sujinnd.json")).unwrap())
            .unwrap();
    let token = metadata["auth_token"].as_str().unwrap().to_string();
    let socket = format!("unix://{}", home.join("run/sujinnd.sock").display());
    let mut client = Client::connect(Some(&socket), Some(&token)).await.unwrap();
    // 这个用例不测试审批，直接设为 auto，避免 plan 策略把任务留在 draft。
    client
        .request(
            SETTINGS_SET,
            json!({ "key": "approval.policy", "value": "auto" }),
        )
        .await
        .unwrap();
    client
        .request(
            SETTINGS_SET,
            json!({ "key": "approval.dangerous_actions", "value": "" }),
        )
        .await
        .unwrap();
    let bot = client
        .request(
            BOTS_CREATE,
            json!({
                "name": "命令行 Bot",
                "role": "执行任务",
                "prompt": "按子任务要求完成工作。",
                "backend": "stub",
                "permission": "write",
            }),
        )
        .await
        .unwrap();
    let bot: BotResult = serde_json::from_value(bot).unwrap();
    let project = tempfile::tempdir().unwrap();
    let task = client
        .request(
            TASKS_CREATE,
            json!({
                "title": "命令行任务",
                "goal": "g",
                "spec": "s",
                "cwd": project.path().to_str().unwrap(),
                "complexity": "simple",
                "subtasks": [{
                    "title": "一步",
                    "description": "d",
                    "acceptance": "a",
                    "bot_id": bot.bot.id,
                }],
            }),
        )
        .await
        .unwrap();
    let task: TaskCreateResult = serde_json::from_value(task).unwrap();

    let list = sujinn(home, &config, &["tasks", "list"]);
    assert!(list.status.success(), "{}", stderr(&list));
    let list_out = stdout(&list);
    assert!(list_out.contains("命令行任务"), "{list_out}");
    assert!(list_out.contains(&task.task.id), "{list_out}");

    // 自动登记的项目也能从命令行看到。
    let projects = sujinn(home, &config, &["projects", "list"]);
    assert!(projects.status.success(), "{}", stderr(&projects));
    let projects_out = stdout(&projects);
    assert!(projects_out.contains("folder"), "{projects_out}");
    assert!(
        projects_out.contains(project.path().to_str().unwrap()),
        "{projects_out}"
    );

    let show = sujinn(home, &config, &["tasks", "get", &task.task.id]);
    assert!(show.status.success(), "{}", stderr(&show));
    let show_out = stdout(&show);
    assert!(show_out.contains("命令行任务"), "{show_out}");
    assert!(show_out.contains("一步"), "{show_out}");

    let pause = sujinn(home, &config, &["tasks", "pause", &task.task.id]);
    assert!(pause.status.success(), "{}", stderr(&pause));
    assert!(stdout(&pause).contains("paused"), "{}", stdout(&pause));

    let cancel = sujinn(home, &config, &["tasks", "cancel", &task.task.id]);
    assert!(cancel.status.success(), "{}", stderr(&cancel));
    assert!(stdout(&cancel).contains("cancelled"), "{}", stdout(&cancel));
}

#[test]
fn settings_audit_secrets_and_approvals_commands_work() {
    let server = Server::start();
    let home = server.home.path();
    let config = home.join("client.json");

    let list = sujinn(home, &config, &["settings", "list"]);
    assert!(list.status.success(), "{}", stderr(&list));
    let out = stdout(&list);
    assert!(out.contains("approval.policy"), "{out}");
    assert!(out.contains("plan"), "the default should be visible: {out}");

    let set = sujinn(
        home,
        &config,
        &["settings", "set", "approval.policy", "auto"],
    );
    assert!(set.status.success(), "{}", stderr(&set));
    assert!(
        stdout(&set).contains("approval.policy = auto"),
        "{}",
        stdout(&set)
    );

    let get = sujinn(home, &config, &["settings", "get", "limits.max_attempts"]);
    assert!(get.status.success(), "{}", stderr(&get));
    assert!(
        stdout(&get).contains("\"value\": \"2\""),
        "{}",
        stdout(&get)
    );

    let audit = sujinn(
        home,
        &config,
        &["audit", "list", "--action", "settings.set"],
    );
    assert!(audit.status.success(), "{}", stderr(&audit));
    assert!(
        stdout(&audit).contains("settings.set"),
        "{}",
        stdout(&audit)
    );

    let secrets = sujinn(home, &config, &["secrets", "DEEPSEEK_API_KEY"]);
    assert!(secrets.status.success(), "{}", stderr(&secrets));
    assert!(stdout(&secrets).contains("unset"), "{}", stdout(&secrets));

    let approvals = sujinn(home, &config, &["approvals", "list", "--status", "pending"]);
    assert!(approvals.status.success(), "{}", stderr(&approvals));
}
