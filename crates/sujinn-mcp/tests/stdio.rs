//! sujinn-mcp 的 stdio 冒烟测试：起一个真实的 `sujinnd`，用 JSON-RPC 调 MCP 工具。

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, Command};

fn find_binary(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut dir = exe.parent();
    while let Some(current) = dir {
        let path = current.join(name);
        if path.is_file() {
            return Some(path);
        }
        dir = current.parent();
    }
    None
}

async fn sujinnd_path() -> Option<PathBuf> {
    if let Some(path) = find_binary("sujinnd") {
        return Some(path);
    }
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(cargo)
        .args(["build", "-q", "-p", "sujinn-server"])
        .status()
        .await
        .ok()?;
    if !status.success() {
        return None;
    }
    find_binary("sujinnd")
}

struct Mcp {
    child: Child,
    stdin: tokio::process::ChildStdin,
    lines: Lines<BufReader<tokio::process::ChildStdout>>,
    next_id: u64,
}

impl Mcp {
    fn start(home: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_sujinn-mcp"))
            .env("SUJINN_HOME", home)
            .env(
                "SUJINN_SERVER",
                format!("unix://{}", home.join("run/sujinnd.sock").display()),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap()).lines();
        Self {
            child,
            stdin,
            lines,
            next_id: 1,
        }
    }

    async fn send(&mut self, message: Value) {
        self.stdin
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn call(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await;
        loop {
            let line = tokio::time::timeout(Duration::from_secs(20), self.lines.next_line())
                .await
                .expect("MCP server did not answer in time")
                .expect("cannot read from MCP server")
                .expect("MCP server closed its stdout");
            let message: Value = serde_json::from_str(&line).expect("MCP emitted invalid JSON");
            if message.get("id").and_then(Value::as_u64) == Some(id) {
                return message;
            }
        }
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
    }
}

fn parse_tool_result(response: &Value) -> Value {
    assert!(response.get("error").is_none(), "{response}");
    let result = &response["result"];
    assert_ne!(
        result.get("isError").and_then(Value::as_bool),
        Some(true),
        "{result}"
    );
    if let Some(structured) = result.get("structuredContent") {
        return structured.clone();
    }
    let text = result["content"][0]["text"]
        .as_str()
        .expect("tool result has no text");
    serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.to_string()))
}

#[tokio::test]
async fn mcp_lists_tools_and_reaches_the_server() {
    let Some(sujinnd) = sujinnd_path().await else {
        eprintln!("sujinnd has not been built; skipping");
        return;
    };
    let home = tempfile::tempdir().unwrap();
    let mut server = Command::new(&sujinnd)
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
    let mut ready = String::new();
    BufReader::new(server.stdout.take().unwrap())
        .read_line(&mut ready)
        .await
        .unwrap();
    let ready: Value = serde_json::from_str(&ready).unwrap();
    assert_eq!(ready["event"], "sujinnd_ready");

    let mut mcp = Mcp::start(home.path());

    let initialized = mcp
        .call(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "0" },
            }),
        )
        .await;
    assert!(initialized.get("error").is_none(), "{initialized}");
    assert_eq!(initialized["result"]["serverInfo"]["name"], "sujinn-mcp");
    mcp.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;

    let listed = mcp.call("tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for expected in [
        "bot_list",
        "bot_create",
        "task_create",
        "subtask_accept",
        "subtask_retry",
    ] {
        assert!(
            names.contains(&expected),
            "missing tool {expected}: {names:?}"
        );
    }

    // 调一个工具：它要通过 Unix socket 和运行时令牌连到 sujinnd。
    let bots = mcp
        .call("tools/call", json!({ "name": "bot_list", "arguments": {} }))
        .await;
    let bots = parse_tool_result(&bots);
    assert_eq!(bots["bots"].as_array().unwrap().len(), 0);

    // 建一个 Bot 再列出来。
    let created = mcp
        .call(
            "tools/call",
            json!({
                "name": "bot_create",
                "arguments": {
                    "name": "审阅者",
                    "role": "只读审阅",
                    "prompt": "你只做审阅。",
                    "backend": "stub",
                    "permission": "read-only",
                }
            }),
        )
        .await;
    let created = parse_tool_result(&created);
    assert_eq!(created["bot"]["name"], "审阅者");
    let bots = mcp
        .call("tools/call", json!({ "name": "bot_list", "arguments": {} }))
        .await;
    let bots = parse_tool_result(&bots);
    assert_eq!(bots["bots"].as_array().unwrap().len(), 1);

    drop(mcp);
    let _ = server.kill().await;
    let _ = server.wait().await;
}
