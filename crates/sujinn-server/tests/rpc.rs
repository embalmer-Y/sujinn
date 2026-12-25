//! 端到端测试：启动真实的 `sujinnd`，通过 WebSocket、Unix socket 和 HTTP 走一遍协议与认证。

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sujinn_proto::{Event, Frame, HelloOk, Response, methods::*, pairing};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::net::UnixStream;
use tokio::net::unix::{OwnedReadHalf, OwnedWriteHalf};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type Ws = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

struct Server {
    child: Child,
    port: u16,
    socket: PathBuf,
    home: PathBuf,
    /// 本机运行时令牌，取自 `run/sujinnd.json`。
    auth_token: String,
    _home: Option<tempfile::TempDir>,
}

impl Server {
    fn start() -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut server = Self::start_in(home.path());
        server._home = Some(home);
        server
    }

    fn start_in(home: &Path) -> Self {
        Self::start_args(home, &[])
    }

    fn start_args(home: &Path, extra: &[&str]) -> Self {
        Self::start_with(home, extra, &[])
    }

    fn start_with(home: &Path, extra: &[&str], envs: &[(&str, &str)]) -> Self {
        // 大部分集成测试不关心审批闸门；默认 auto、危险动作不拦。需要测试审批的用例
        // 在启动前用 configure_home 设置 approval.policy / approval.dangerous_actions。
        default_test_settings(home);
        let mut command = Command::new(env!("CARGO_BIN_EXE_sujinnd"));
        command.args([
            "serve",
            "--home",
            home.to_str().unwrap(),
            "--port",
            "0",
            "--lead",
            "stub",
        ]);
        command.args(extra);
        for (key, value) in envs {
            command.env(key, value);
        }
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdout = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        stdout
            .read_line(&mut line)
            .expect("sujinnd did not print a ready line");
        let ready: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("bad ready line {line:?}: {e}"));
        assert_eq!(ready["event"], "sujinnd_ready");
        let metadata: Value =
            serde_json::from_str(&std::fs::read_to_string(home.join("run/sujinnd.json")).unwrap())
                .unwrap();
        Self {
            port: ready["port"].as_u64().unwrap() as u16,
            socket: PathBuf::from(ready["socket"].as_str().unwrap()),
            home: home.to_path_buf(),
            auth_token: metadata["auth_token"].as_str().unwrap().to_string(),
            child,
            _home: None,
        }
    }

    fn ws_url(&self) -> String {
        format!("ws://127.0.0.1:{}/rpc", self.port)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 在启动服务端之前先把设置写进数据目录（目前还没有 settings.set 的 RPC）。
fn configure_home(home: &Path, settings: &[(&str, &str)]) {
    let paths = sujinn_core::Paths::resolve(Some(home)).unwrap();
    std::fs::create_dir_all(&paths.home).unwrap();
    let db = sujinn_core::Db::open(&paths.db).unwrap();
    for (key, value) in settings {
        sujinn_core::settings::set(&db, key, value, "test").unwrap();
    }
}

fn default_test_settings(home: &Path) {
    let paths = sujinn_core::Paths::resolve(Some(home)).unwrap();
    std::fs::create_dir_all(&paths.home).unwrap();
    let db = sujinn_core::Db::open(&paths.db).unwrap();
    if sujinn_core::settings::get(&db, "approval.policy")
        .unwrap()
        .is_none()
    {
        sujinn_core::settings::set(&db, "approval.policy", "auto", "test").unwrap();
    }
    if sujinn_core::settings::get(&db, "approval.dangerous_actions")
        .unwrap()
        .is_none()
    {
        sujinn_core::settings::set(&db, "approval.dangerous_actions", "", "test").unwrap();
    }
}

fn git(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap()
}

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let output = git(dir, args);
    assert!(
        output.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn init_git_repo(path: &Path) {
    let init = Command::new("git")
        .args(["init", "-q", "-b", "main"])
        .arg(path)
        .output()
        .unwrap();
    assert!(
        init.status.success(),
        "git init failed: {}",
        String::from_utf8_lossy(&init.stderr)
    );
    git_ok(path, &["config", "user.name", "test"]);
    git_ok(path, &["config", "user.email", "test@example.com"]);
    std::fs::write(path.join("base.txt"), "base\n").unwrap();
    git_ok(path, &["add", "."]);
    git_ok(path, &["commit", "-q", "-m", "initial"]);
}

fn git_branch_exists(repo: &Path, branch: &str) -> bool {
    let full = format!("refs/heads/{branch}");
    git(repo, &["show-ref", "--verify", "--quiet", &full])
        .status
        .success()
}

async fn create_simple_task(
    ws: &mut Ws,
    id: u64,
    bot_id: &str,
    cwd: &Path,
    title: &str,
) -> TaskCreateResult {
    let response = request(
        ws,
        id,
        TASKS_CREATE,
        json!({
            "title": title,
            "goal": "goal",
            "spec": "# spec\n- acceptance",
            "cwd": cwd.to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "一步",
                "description": "按规格完成这一步",
                "acceptance": "结果可以验证",
                "bot_id": bot_id,
            }],
        }),
    )
    .await;
    assert!(response.ok, "{response:?}");
    serde_json::from_value(response.r.unwrap()).unwrap()
}

fn hello(token: Option<&str>) -> String {
    json!({
        "t": "hello",
        "protocol": 1,
        "min_server": 1,
        "client": { "name": "test", "version": "0" },
        "capabilities": [],
        "token": token,
    })
    .to_string()
}

fn request_text(id: u64, method: &str, params: Value) -> String {
    json!({ "t": "req", "id": id, "m": method, "p": params }).to_string()
}

fn request_text_idem(id: u64, method: &str, params: Value, idem: &str) -> String {
    json!({ "t": "req", "id": id, "m": method, "p": params, "idem": idem }).to_string()
}

async fn next_message(ws: &mut Ws) -> WsMessage {
    match ws.next().await {
        Some(Ok(message)) => message,
        other => panic!("connection ended: {other:?}"),
    }
}

async fn next_frame(ws: &mut Ws) -> Frame {
    loop {
        match next_message(ws).await {
            WsMessage::Text(text) => {
                return serde_json::from_str(&text).expect("invalid frame from the server");
            }
            _ => continue,
        }
    }
}

/// 发送 hello，不读回应。
async fn open_ws(server: &Server, token: Option<&str>) -> Ws {
    let (mut ws, _) = tokio_tungstenite::connect_async(server.ws_url())
        .await
        .unwrap();
    ws.send(WsMessage::Text(hello(token).into())).await.unwrap();
    ws
}

async fn connect_ws(server: &Server, token: &str) -> (Ws, HelloOk) {
    let mut ws = open_ws(server, Some(token)).await;
    match next_frame(&mut ws).await {
        Frame::HelloOk(ok) => (ws, ok),
        other => panic!("expected hello.ok, got {other:?}"),
    }
}

async fn request(ws: &mut Ws, id: u64, method: &str, params: Value) -> Response {
    ws.send(WsMessage::Text(request_text(id, method, params).into()))
        .await
        .unwrap();
    match next_frame(ws).await {
        Frame::Res(response) => {
            assert_eq!(response.id, id);
            response
        }
        other => panic!("expected a response, got {other:?}"),
    }
}

/// 订阅事件。返回订阅结果。
async fn subscribe(ws: &mut Ws, id: u64, params: Value) -> EventsSubscribeResult {
    ws.send(WsMessage::Text(
        request_text(id, EVENTS_SUBSCRIBE, params).into(),
    ))
    .await
    .unwrap();
    match next_frame(ws).await {
        Frame::Res(response) => {
            assert_eq!(response.id, id);
            assert!(response.ok, "{response:?}");
            serde_json::from_value(response.r.unwrap()).unwrap()
        }
        other => panic!("expected a response, got {other:?}"),
    }
}

/// 读帧，直到收到主 Bot 一轮结束的事件（和可选的请求响应）。
///
/// 主 Bot 的回复是异步的：`chat.send` 先返回，`lead.*` 事件随后到达。
async fn collect_turn(ws: &mut Ws, response_id: Option<u64>) -> (Option<Response>, Vec<Event>) {
    let mut response = None;
    let mut events = Vec::new();
    loop {
        match next_frame(ws).await {
            Frame::Res(res) => {
                if Some(res.id) == response_id {
                    response = Some(res);
                }
            }
            Frame::Ev(event) => {
                let end = event.k == KIND_LEAD_TURN_END;
                events.push(event);
                if end && (response_id.is_none() || response.is_some()) {
                    break;
                }
            }
            Frame::Resync(_) => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    (response, events)
}

/// 等主 Bot 把当前所有消息都回复完：历史里的消息数达到 `expected`。
async fn wait_for_messages(
    ws: &mut Ws,
    mut id: u64,
    expected: usize,
) -> Vec<sujinn_proto::methods::Message> {
    for _ in 0..200 {
        let history = request(ws, id, CHAT_HISTORY, json!({ "limit": 100 })).await;
        id += 1;
        let history: ChatHistoryResult = serde_json::from_value(history.r.unwrap()).unwrap();
        if history.messages.len() >= expected {
            return history.messages;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the lead did not store {expected} messages");
}

/// 握手被拒：先收到一个 id 为 0 的错误响应，再收到带关闭码的 Close 帧。
async fn assert_refused(ws: &mut Ws, code: &str, close: u16) {
    match next_frame(ws).await {
        Frame::Res(response) => {
            assert_eq!(response.id, 0);
            assert_eq!(response.e.unwrap().code, code);
        }
        other => panic!("expected an error response, got {other:?}"),
    }
    match next_message(ws).await {
        WsMessage::Close(Some(frame)) => assert_eq!(u16::from(frame.code), close),
        other => panic!("expected a close frame, got {other:?}"),
    }
}

struct UnixConn {
    writer: OwnedWriteHalf,
    lines: Lines<BufReader<OwnedReadHalf>>,
}

impl UnixConn {
    /// 用本机运行时令牌连接并完成握手。
    async fn connect(server: &Server) -> Self {
        let stream = UnixStream::connect(&server.socket).await.unwrap();
        let (reader, writer) = stream.into_split();
        let mut conn = Self {
            writer,
            lines: BufReader::new(reader).lines(),
        };
        conn.write(&hello(Some(&server.auth_token))).await;
        assert!(matches!(conn.read().await, Frame::HelloOk(_)));
        conn
    }

    async fn write(&mut self, text: &str) {
        self.writer
            .write_all(format!("{text}\n").as_bytes())
            .await
            .unwrap();
    }

    async fn read(&mut self) -> Frame {
        let line = self
            .lines
            .next_line()
            .await
            .unwrap()
            .expect("the server closed the connection");
        serde_json::from_str(&line).unwrap()
    }

    async fn request(&mut self, id: u64, method: &str, params: Value) -> Response {
        self.write(&request_text(id, method, params)).await;
        match self.read().await {
            Frame::Res(response) => {
                assert_eq!(response.id, id);
                response
            }
            other => panic!("expected a response, got {other:?}"),
        }
    }
}

#[tokio::test]
async fn websocket_serves_status_chat_and_events() {
    let server = Server::start();
    let (mut ws, ok) = connect_ws(&server, &server.auth_token).await;
    assert_eq!(ok.protocol, 1);
    assert_eq!(ok.min_client, 1);
    assert_eq!(ok.server.name, "sujinnd");
    assert_eq!(ok.principal, "local");
    assert!(ok.capabilities.iter().any(|cap| cap == "chat.v1"));
    assert!(ok.capabilities.iter().any(|cap| cap == "pairing.v1"));

    let status = request(&mut ws, 1, STATUS_GET, Value::Null).await;
    assert!(status.ok);
    let status: StatusGetResult = serde_json::from_value(status.r.unwrap()).unwrap();
    assert_eq!(status.protocol, 1);
    assert_eq!(status.lead, "stub");
    assert_eq!(status.messages, 0);
    assert!(
        status
            .backends
            .iter()
            .any(|b| b.id == "stub" && b.available)
    );
    assert!(status.backends.iter().any(|b| b.id == "dsh"));

    let unknown = request(&mut ws, 2, "nope.nope", Value::Null).await;
    assert_eq!(unknown.e.unwrap().code, "method_not_found");

    let bad_params = request(&mut ws, 3, CHAT_SEND, json!({ "text": "   " })).await;
    assert_eq!(bad_params.e.unwrap().code, "invalid_params");

    let subscription = subscribe(&mut ws, 4, json!({ "since": 0 })).await;

    // 主 Bot 的回复是异步的：chat.send 立即返回，回复和一轮结束随后以事件到达。
    ws.send(WsMessage::Text(
        request_text(5, CHAT_SEND, json!({ "text": "你好" })).into(),
    ))
    .await
    .unwrap();
    let (response, first_turn) = collect_turn(&mut ws, Some(5)).await;
    let response = response.expect("no response to chat.send");
    assert!(response.ok);
    let sent: ChatSendResult = serde_json::from_value(response.r.unwrap()).unwrap();
    assert!(sent.reply.is_none(), "the reply must arrive through events");

    let kinds: Vec<&str> = first_turn.iter().map(|e| e.k.as_str()).collect();
    assert_eq!(kinds[0], KIND_CHAT_USER_MESSAGE);
    assert!(kinds.contains(&KIND_LEAD_TURN_START));
    assert!(kinds.contains(&KIND_LEAD_TEXT));
    assert!(kinds.contains(&KIND_CHAT_LEAD_MESSAGE));
    assert_eq!(kinds.last(), Some(&KIND_LEAD_TURN_END));
    let lead_message = first_turn
        .iter()
        .find(|e| e.k == KIND_CHAT_LEAD_MESSAGE)
        .unwrap();
    assert!(
        lead_message.d["message"]["content"]
            .as_str()
            .unwrap()
            .contains("你好")
    );
    let last_id = first_turn.last().unwrap().id;

    // 新消息实时推送，序号继续增加。
    ws.send(WsMessage::Text(
        request_text(6, CHAT_SEND, json!({ "text": "再来一条" })).into(),
    ))
    .await
    .unwrap();
    let (response, second_turn) = collect_turn(&mut ws, Some(6)).await;
    assert!(response.expect("no response to chat.send").ok);
    assert!(second_turn.iter().all(|e| e.id > last_id));
    assert_eq!(
        second_turn
            .iter()
            .filter(|e| e.k == KIND_CHAT_LEAD_MESSAGE)
            .count(),
        1
    );

    let history = request(&mut ws, 7, CHAT_HISTORY, json!({ "limit": 10 })).await;
    let history: ChatHistoryResult = serde_json::from_value(history.r.unwrap()).unwrap();
    assert_eq!(history.messages.len(), 4);
    assert_eq!(history.messages[0].role, "user");
    assert_eq!(history.messages[1].role, "lead");

    let unsubscribed = request(
        &mut ws,
        8,
        EVENTS_UNSUBSCRIBE,
        json!({ "subscription_id": subscription.subscription_id }),
    )
    .await;
    assert!(unsubscribed.ok);

    let again = request(
        &mut ws,
        9,
        EVENTS_UNSUBSCRIBE,
        json!({ "subscription_id": subscription.subscription_id }),
    )
    .await;
    assert_eq!(again.e.unwrap().code, "not_found");
}

#[tokio::test]
async fn subscription_without_since_only_delivers_new_events() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;

    let _ = request(&mut ws, 1, CHAT_SEND, json!({ "text": "旧消息" })).await;
    // 等第一轮结束，再订阅：旧消息的事件不应该补发。
    wait_for_messages(&mut ws, 100, 2).await;
    let subscribed = request(&mut ws, 2, EVENTS_SUBSCRIBE, json!({})).await;
    assert!(subscribed.ok);

    ws.send(WsMessage::Text(
        request_text(3, CHAT_SEND, json!({ "text": "新消息" })).into(),
    ))
    .await
    .unwrap();
    let (response, events) = collect_turn(&mut ws, Some(3)).await;
    assert!(response.unwrap().ok);
    // 只会有新消息的事件；旧消息的不会补发。
    let user_event = events
        .iter()
        .find(|e| e.k == KIND_CHAT_USER_MESSAGE)
        .unwrap();
    assert_eq!(user_event.d["message"]["content"], "新消息");
    assert!(events.iter().all(|e| {
        !e.d.get("message")
            .and_then(|m| m.get("content"))
            .and_then(Value::as_str)
            .is_some_and(|content| content.contains("旧消息"))
    }));
}

#[tokio::test]
async fn subscription_can_filter_kinds() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;

    let subscription = subscribe(
        &mut ws,
        1,
        json!({ "since": 0, "kinds": [KIND_CHAT_LEAD_MESSAGE, KIND_LEAD_TURN_END] }),
    )
    .await;
    ws.send(WsMessage::Text(
        request_text(2, CHAT_SEND, json!({ "text": "过滤" })).into(),
    ))
    .await
    .unwrap();
    let (response, events) = collect_turn(&mut ws, Some(2)).await;
    assert!(response.unwrap().ok);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].k, KIND_CHAT_LEAD_MESSAGE);
    assert_eq!(events[1].k, KIND_LEAD_TURN_END);
    let _ = subscription;
}

#[tokio::test]
async fn a_cursor_ahead_of_the_log_requires_resync() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let response = request(&mut ws, 1, EVENTS_SUBSCRIBE, json!({ "since": 9999 })).await;
    let error = response.e.unwrap();
    assert_eq!(error.code, "resync_required");
    assert_eq!(error.data.unwrap()["last_event_id"], 0);
}

#[tokio::test]
async fn unix_socket_serves_the_same_protocol() {
    let server = Server::start();
    let mut conn = UnixConn::connect(&server).await;

    let status = conn.request(1, STATUS_GET, Value::Null).await;
    assert!(status.ok);

    conn.write(r#"{"t":"ping","ts":42}"#).await;
    match conn.read().await {
        Frame::Pong(pong) => assert_eq!(pong.ts, 42),
        other => panic!("expected a pong, got {other:?}"),
    }
}

#[tokio::test]
async fn first_frame_must_be_hello() {
    let server = Server::start();
    let stream = UnixStream::connect(&server.socket).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();

    writer
        .write_all(b"{\"t\":\"req\",\"id\":1,\"m\":\"status.get\"}\n")
        .await
        .unwrap();
    let first = lines.next_line().await.unwrap().unwrap();
    match serde_json::from_str::<Frame>(&first).unwrap() {
        Frame::Res(response) => {
            assert_eq!(response.id, 0);
            assert_eq!(response.e.unwrap().code, "protocol_error");
        }
        other => panic!("expected an error response, got {other:?}"),
    }
    assert!(lines.next_line().await.unwrap().is_none());
}

#[tokio::test]
async fn handshake_requires_a_valid_token() {
    let server = Server::start();

    let mut ws = open_ws(&server, None).await;
    assert_refused(&mut ws, "unauthorized", 4001).await;

    let mut ws = open_ws(&server, Some("0123456789abcdef")).await;
    assert_refused(&mut ws, "unauthorized", 4001).await;

    // Unix socket 也一样。
    let stream = UnixStream::connect(&server.socket).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    writer
        .write_all(format!("{}\n", hello(None)).as_bytes())
        .await
        .unwrap();
    let first = lines.next_line().await.unwrap().unwrap();
    match serde_json::from_str::<Frame>(&first).unwrap() {
        Frame::Res(response) => assert_eq!(response.e.unwrap().code, "unauthorized"),
        other => panic!("expected an error response, got {other:?}"),
    }
    assert!(lines.next_line().await.unwrap().is_none());
}

#[tokio::test]
async fn incompatible_clients_are_told_to_upgrade() {
    let server = Server::start();

    // 协议版本 0：太旧。
    let (mut ws, _) = tokio_tungstenite::connect_async(server.ws_url())
        .await
        .unwrap();
    ws.send(WsMessage::Text(
        json!({
            "t": "hello",
            "protocol": 0,
            "min_server": 1,
            "client": { "name": "old", "version": "0" },
            "token": server.auth_token,
        })
        .to_string()
        .into(),
    ))
    .await
    .unwrap();
    assert_refused(&mut ws, "client_too_old", 4002).await;

    // 缺版本号：按 0 处理。
    let (mut raw, _) = tokio_tungstenite::connect_async(server.ws_url())
        .await
        .unwrap();
    raw.send(WsMessage::Text(
        json!({ "t": "hello", "client": { "name": "old", "version": "0" }, "token": server.auth_token })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    assert_refused(&mut raw, "client_too_old", 4002).await;

    // 要求服务端至少 99：服务端太旧。
    let (mut raw, _) = tokio_tungstenite::connect_async(server.ws_url())
        .await
        .unwrap();
    raw.send(WsMessage::Text(
        json!({ "t": "hello", "protocol": 1, "min_server": 99, "client": { "name": "new", "version": "9" }, "token": server.auth_token })
            .to_string()
            .into(),
    ))
    .await
    .unwrap();
    assert_refused(&mut raw, "server_too_old", 4002).await;
}

#[tokio::test]
async fn websocket_upgrade_checks_origin_and_host() {
    let server = Server::start();
    let host = format!("Host: 127.0.0.1:{}\r\n", server.port);

    // 域名被解析到本机的 DNS 重绑定：Host 不是本机地址，拒绝。
    let response = raw_upgrade(server.port, "Host: evil.example.com\r\n").await;
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");

    // 跨站 Origin 配本机 Host：同样拒绝。
    let response = raw_upgrade(
        server.port,
        &format!("{host}Origin: http://evil.example.com\r\n"),
    )
    .await;
    assert!(response.starts_with("HTTP/1.1 403"), "{response}");

    // 不带 Origin 的非浏览器客户端（本机 Host）：放行。
    let response = raw_upgrade(server.port, &host).await;
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");

    // 同源页面：放行。
    let origin = format!("http://127.0.0.1:{}", server.port);
    let response = raw_upgrade(server.port, &format!("{host}Origin: {origin}\r\n")).await;
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");
}

/// 不经 WebSocket 客户端库，直接发一条升级请求，返回响应的头部。
async fn raw_upgrade(port: u16, extra_headers: &str) -> String {
    use tokio::io::AsyncReadExt;
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let request = format!(
        "GET /rpc HTTP/1.1\r\n{extra_headers}Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
            .await
            .expect("the server did not answer the upgrade request");
        let n = read.unwrap_or(0);
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buf[..n]);
        if response.windows(4).any(|window| window == b"\r\n\r\n") {
            break;
        }
    }
    String::from_utf8_lossy(&response).to_string()
}

#[tokio::test]
async fn pairing_exchange_and_revocation() {
    let server = Server::start();
    let mut local = UnixConn::connect(&server).await;

    // 本机生成配对链接。
    let offer = local
        .request(1, PAIRING_CREATE_OFFER, json!({ "label": "phone" }))
        .await;
    assert!(offer.ok);
    let offer: PairingCreateOfferResult = serde_json::from_value(offer.r.unwrap()).unwrap();
    let target = pairing::parse_pairing_url(&offer.pairing_url).unwrap();
    assert_eq!(target.endpoint, server.ws_url());
    let web_url = offer.web_url.unwrap();
    assert!(web_url.starts_with(&format!("http://127.0.0.1:{}/#pair=", server.port)));
    assert_eq!(pairing::parse_web_url(&web_url).unwrap(), target);

    // 票据登录：只能换票。
    let (mut ws, ok) = connect_ws(&server, &target.ticket).await;
    assert_eq!(ok.principal, "ticket");
    assert_eq!(
        request(&mut ws, 1, CHAT_SEND, json!({ "text": "hi" }))
            .await
            .e
            .unwrap()
            .code,
        "forbidden"
    );
    let whoami: AuthWhoamiResult = serde_json::from_value(
        request(&mut ws, 2, AUTH_WHOAMI, Value::Null)
            .await
            .r
            .unwrap(),
    )
    .unwrap();
    assert_eq!(whoami.principal, "ticket");

    let device_token = "a".repeat(64);
    let exchanged = request(
        &mut ws,
        3,
        PAIRING_EXCHANGE_TICKET,
        json!({ "ticket": target.ticket, "device_token": device_token, "label": "phone" }),
    )
    .await;
    assert!(exchanged.ok, "{exchanged:?}");
    let device_id = serde_json::from_value::<PairingExchangeTicketResult>(exchanged.r.unwrap())
        .unwrap()
        .device_id;

    // 同一张票据不能再换。
    let again = request(
        &mut ws,
        4,
        PAIRING_EXCHANGE_TICKET,
        json!({ "ticket": target.ticket, "device_token": "b".repeat(64) }),
    )
    .await;
    assert_eq!(again.e.unwrap().code, "ticket_already_exchanged");

    // 票据格式不对的设备令牌被拒。
    let second = local.request(2, PAIRING_CREATE_OFFER, json!({})).await;
    let second: PairingCreateOfferResult = serde_json::from_value(second.r.unwrap()).unwrap();
    let bad = local
        .request(
            3,
            PAIRING_EXCHANGE_TICKET,
            json!({ "ticket": second.ticket, "device_token": "short" }),
        )
        .await;
    assert_eq!(bad.e.unwrap().code, "invalid_device_token");
    drop(ws);

    // 设备令牌登录：票据作废。
    let (mut ws, ok) = connect_ws(&server, &device_token).await;
    assert_eq!(ok.principal, "device");
    assert_eq!(ok.device.unwrap().id, device_id);
    assert!(
        request(&mut ws, 1, CHAT_SEND, json!({ "text": "来自手机" }))
            .await
            .ok
    );
    assert_eq!(
        request(&mut ws, 2, PAIRING_CREATE_OFFER, json!({}))
            .await
            .e
            .unwrap()
            .code,
        "forbidden"
    );
    assert_eq!(
        request(&mut ws, 3, AUTH_LIST_DEVICES, Value::Null)
            .await
            .e
            .unwrap()
            .code,
        "forbidden"
    );
    assert_eq!(
        request(
            &mut ws,
            4,
            AUTH_REVOKE_DEVICE,
            json!({ "device_id": "someone-else" })
        )
        .await
        .e
        .unwrap()
        .code,
        "forbidden"
    );

    let mut stale = open_ws(&server, Some(&target.ticket)).await;
    assert_refused(&mut stale, "unauthorized", 4001).await;

    // 本机列出设备并撤销。
    let devices = local.request(4, AUTH_LIST_DEVICES, Value::Null).await;
    let devices: AuthListDevicesResult = serde_json::from_value(devices.r.unwrap()).unwrap();
    assert_eq!(devices.devices.len(), 2);
    let phone = devices
        .devices
        .iter()
        .find(|device| device.id == device_id)
        .unwrap();
    assert_eq!(phone.label.as_deref(), Some("phone"));
    assert!(phone.last_seen_at.is_some());

    let revoked = local
        .request(5, AUTH_REVOKE_DEVICE, json!({ "device_id": device_id }))
        .await;
    assert!(revoked.ok);

    // 设备的连接被立即断开。
    match next_frame(&mut ws).await {
        Frame::Res(response) => assert_eq!(response.e.unwrap().code, "unauthorized"),
        other => panic!("expected an error response, got {other:?}"),
    }
    let mut revoked_ws = open_ws(&server, Some(&device_token)).await;
    assert_refused(&mut revoked_ws, "unauthorized", 4001).await;
}

#[tokio::test]
async fn idempotent_send_returns_the_first_result() {
    let home = tempfile::tempdir().unwrap();
    let first_id = {
        let server = Server::start_in(home.path());
        let mut conn = UnixConn::connect(&server).await;
        let params = json!({ "text": "只发一次" });
        conn.write(&request_text_idem(1, CHAT_SEND, params.clone(), "key-1"))
            .await;
        let first = match conn.read().await {
            Frame::Res(response) => response,
            other => panic!("expected a response, got {other:?}"),
        };
        conn.write(&request_text_idem(2, CHAT_SEND, params, "key-1"))
            .await;
        let second = match conn.read().await {
            Frame::Res(response) => response,
            other => panic!("expected a response, got {other:?}"),
        };
        assert_eq!(first.r, second.r);
        // 等主 Bot 回复完：只有一条用户消息和一条回复，第二次幂等请求没有再触发一轮。
        let messages = wait_unix_messages(&mut conn, 3, 2).await;
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].role, "user");
        assert_eq!(messages[1].role, "lead");
        serde_json::from_value::<ChatSendResult>(first.r.unwrap())
            .unwrap()
            .message_id
    };

    // 重启后同一个键仍然返回第一次的结果。
    let server = Server::start_in(home.path());
    let mut conn = UnixConn::connect(&server).await;
    conn.write(&request_text_idem(
        1,
        CHAT_SEND,
        json!({ "text": "只发一次" }),
        "key-1",
    ))
    .await;
    let again = match conn.read().await {
        Frame::Res(response) => response,
        other => panic!("expected a response, got {other:?}"),
    };
    let again: ChatSendResult = serde_json::from_value(again.r.unwrap()).unwrap();
    assert_eq!(again.message_id, first_id);
    // 给主 Bot 一点时间：如果幂等键失效，这里会多出一轮回复。
    tokio::time::sleep(Duration::from_millis(200)).await;
    let history = conn.request(2, CHAT_HISTORY, json!({})).await;
    let history: ChatHistoryResult = serde_json::from_value(history.r.unwrap()).unwrap();
    assert_eq!(history.messages.len(), 2);
}

async fn wait_unix_messages(
    conn: &mut UnixConn,
    mut id: u64,
    expected: usize,
) -> Vec<sujinn_proto::methods::Message> {
    for _ in 0..200 {
        let history = conn
            .request(id, CHAT_HISTORY, json!({ "limit": 100 }))
            .await;
        id += 1;
        let history: ChatHistoryResult = serde_json::from_value(history.r.unwrap()).unwrap();
        if history.messages.len() >= expected {
            return history.messages;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the lead did not store {expected} messages");
}

#[tokio::test]
async fn oversized_unix_frames_close_the_connection() {
    let server = Server::start();
    let stream = UnixStream::connect(&server.socket).await.unwrap();
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    writer
        .write_all(format!("{}\n", hello(Some(&server.auth_token))).as_bytes())
        .await
        .unwrap();
    assert!(matches!(
        serde_json::from_str::<Frame>(&lines.next_line().await.unwrap().unwrap()).unwrap(),
        Frame::HelloOk(_)
    ));

    let big = "x".repeat(1024 * 1024 + 16);
    let _ = writer.write_all(format!("{big}\n").as_bytes()).await;
    let closed = tokio::time::timeout(Duration::from_secs(5), lines.next_line())
        .await
        .expect("the server did not close the connection");
    assert!(
        matches!(closed, Ok(None) | Err(_)),
        "expected the connection to close, got {closed:?}"
    );
}

#[tokio::test]
async fn health_endpoints_are_public() {
    let server = Server::start();
    for path in ["/api/health", "/api/live", "/api/ready"] {
        let response = http_get(server.port, path).await;
        assert!(
            response.starts_with("HTTP/1.1 200 OK"),
            "{path} returned {response:?}"
        );
    }
    let health = http_get(server.port, "/api/health").await;
    assert!(health.contains("\"status\":\"ok\""), "{health}");
}

#[tokio::test]
async fn serves_the_web_client_and_falls_back_to_index() {
    let home = tempfile::tempdir().unwrap();
    let web = tempfile::tempdir().unwrap();
    std::fs::write(
        web.path().join("index.html"),
        "<!doctype html><title>sujinn test page</title>",
    )
    .unwrap();
    let server = Server::start_args(home.path(), &["--web-dist", web.path().to_str().unwrap()]);

    let root = http_get(server.port, "/").await;
    assert!(
        root.starts_with("HTTP/1.1 200 OK") && root.contains("sujinn test page"),
        "{root}"
    );
    // 单页应用的路由回退到 index.html。
    let deep = http_get(server.port, "/some/spa/route").await;
    assert!(deep.contains("sujinn test page"), "{deep}");
}

async fn http_get(port: u16, path: &str) -> String {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut response = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut stream, &mut response)
        .await
        .unwrap();
    response
}

#[tokio::test]
async fn state_survives_a_restart() {
    let home = tempfile::tempdir().unwrap();
    {
        let server = Server::start_in(home.path());
        let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
        let sent = request(&mut ws, 1, CHAT_SEND, json!({ "text": "重启前" })).await;
        assert!(sent.ok);
        wait_for_messages(&mut ws, 10, 2).await;
    }
    let server = Server::start_in(home.path());
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let history = request(&mut ws, 1, CHAT_HISTORY, json!({})).await;
    let history: ChatHistoryResult = serde_json::from_value(history.r.unwrap()).unwrap();
    assert_eq!(history.messages.len(), 2);
    assert_eq!(history.messages[0].content, "重启前");
}

#[test]
fn socket_and_metadata_are_removed_on_shutdown() {
    let home = tempfile::tempdir().unwrap();
    let mut server = Server::start_in(home.path());
    let socket = server.socket.clone();
    let metadata = server.home.join("run/sujinnd.json");
    assert!(socket.exists());
    assert!(metadata.exists());

    let killed = Command::new("kill")
        .args(["-TERM", &server.child.id().to_string()])
        .status()
        .unwrap();
    assert!(killed.success());
    let status = server.child.wait().unwrap();
    assert!(status.success(), "sujinnd exited with {status}");
    assert!(!socket.exists(), "socket file was left behind");
    assert!(!metadata.exists(), "metadata file was left behind");
}

#[test]
fn a_second_instance_on_the_same_home_is_refused() {
    let server = Server::start();
    let output = Command::new(env!("CARGO_BIN_EXE_sujinnd"))
        .args([
            "serve",
            "--home",
            server.home.to_str().unwrap(),
            "--port",
            "0",
        ])
        .stderr(Stdio::piped())
        .stdout(Stdio::null())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("another sujinnd"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    // 原实例的 socket 没有被动过。
    assert!(server.socket.exists());
}

#[test]
fn refuses_a_non_loopback_bind_without_allow_insecure() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_sujinnd"))
        .args([
            "serve",
            "--home",
            home.path().to_str().unwrap(),
            "--bind",
            "0.0.0.0",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("--allow-insecure"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(unix)]
#[test]
fn data_directory_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let server = Server::start();
    for (path, expected) in [
        (server.home.clone(), 0o700),
        (server.home.join("sujinn.db"), 0o600),
        (server.home.join("run/sujinnd.json"), 0o600),
        (server.home.join("run/sujinnd.lock"), 0o600),
    ] {
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, expected, "{}", path.display());
    }
}

#[tokio::test]
async fn orchestrator_runs_a_subtask_and_the_lead_accepts_it() {
    use sujinn_proto::methods::{BotResult, SubtaskResult, TaskCreateResult, TaskDetail};

    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;

    let created_bot = request(
        &mut ws,
        1,
        BOTS_CREATE,
        json!({
            "name": "后端工程师",
            "role": "实现后端接口",
            "prompt": "你负责写后端代码，改完要说明验证结果。",
            "backend": "stub",
            "permission": "write",
        }),
    )
    .await;
    assert!(created_bot.ok, "{created_bot:?}");
    let bot: BotResult = serde_json::from_value(created_bot.r.unwrap()).unwrap();
    assert_eq!(bot.bot.status, "active");

    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "加登录接口",
            "goal": "实现 POST /login",
            "spec": "# 加登录接口\n## 验收标准\n- 返回 200",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "写接口",
                "description": "实现 POST /login",
                "acceptance": "返回 200",
                "bot_id": bot.bot.id,
                "kind": "write",
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    let subtask_id = created.subtasks[0].id.clone();
    assert_eq!(created.subtasks[0].status, "pending");

    let detail = wait_for_subtask_status(&mut ws, &task_id, "awaiting_review").await;
    assert!(
        detail.subtasks[0]
            .result
            .as_deref()
            .unwrap_or("")
            .contains("加登录接口"),
        "{detail:?}"
    );
    assert_eq!(detail.task.status, "active");
    assert!(
        server
            .home
            .join("tasks")
            .join(&task_id)
            .join("spec.md")
            .is_file(),
        "the spec file must be written under the data directory"
    );

    let accepted = request(
        &mut ws,
        10,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": subtask_id }),
    )
    .await;
    assert!(accepted.ok, "{accepted:?}");
    let accepted: SubtaskResult = serde_json::from_value(accepted.r.unwrap()).unwrap();
    assert_eq!(accepted.subtask.status, "done");

    let detail = request(&mut ws, 11, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");

    // 返工：补充要求后任务重新打开，跑完再验收。
    let sent = request(
        &mut ws,
        12,
        SUBTASKS_SEND,
        json!({ "subtask_id": subtask_id, "message": "返回体里写清错误码" }),
    )
    .await;
    assert!(sent.ok, "{sent:?}");
    let detail = wait_for_subtask_status(&mut ws, &task_id, "awaiting_review").await;
    assert_eq!(detail.task.status, "active");
    assert!(
        detail.subtasks[0]
            .result
            .as_deref()
            .unwrap_or("")
            .contains("返回体里写清错误码"),
        "the retry note should reach the worker: {detail:?}"
    );
    let accepted = request(
        &mut ws,
        13,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": subtask_id }),
    )
    .await;
    assert!(accepted.ok);
    let detail = request(&mut ws, 14, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");
}

async fn wait_for_subtask_status(
    ws: &mut Ws,
    task_id: &str,
    status: &str,
) -> sujinn_proto::methods::TaskDetail {
    for _ in 0..200 {
        let detail = request(ws, 1000, TASKS_GET, json!({ "task_id": task_id })).await;
        let detail: sujinn_proto::methods::TaskDetail =
            serde_json::from_value(detail.r.unwrap()).unwrap();
        if detail
            .subtasks
            .iter()
            .all(|subtask| subtask.status == status)
        {
            return detail;
        }
        for subtask in &detail.subtasks {
            assert_ne!(
                subtask.status, "failed",
                "subtask failed while waiting for {status}: {detail:?}"
            );
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("subtasks did not reach {status}");
}

/// 等某一个子任务到达指定状态。
async fn wait_for_one_subtask(
    ws: &mut Ws,
    task_id: &str,
    subtask_id: &str,
    status: &str,
) -> sujinn_proto::methods::TaskDetail {
    for _ in 0..300 {
        let detail = request(ws, 1001, TASKS_GET, json!({ "task_id": task_id })).await;
        let detail: sujinn_proto::methods::TaskDetail =
            serde_json::from_value(detail.r.unwrap()).unwrap();
        if let Some(subtask) = detail
            .subtasks
            .iter()
            .find(|subtask| subtask.id == subtask_id)
        {
            if subtask.status == status {
                return detail;
            }
            if subtask.status == "failed" && status != "failed" {
                panic!("subtask failed while waiting for {status}: {detail:?}");
            }
        } else {
            panic!("subtask {subtask_id} vanished: {detail:?}");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("subtask did not reach {status}");
}

async fn create_stub_bot(
    ws: &mut Ws,
    id: u64,
    name: &str,
    permission: &str,
) -> sujinn_proto::methods::Bot {
    let response = request(
        ws,
        id,
        BOTS_CREATE,
        json!({
            "name": name,
            "role": "执行任务",
            "prompt": "按子任务要求完成工作。",
            "backend": "stub",
            "permission": permission,
        }),
    )
    .await;
    assert!(response.ok, "{response:?}");
    let bot: sujinn_proto::methods::BotResult =
        serde_json::from_value(response.r.unwrap()).unwrap();
    bot.bot
}

#[tokio::test]
async fn task_creation_validates_bots_kind_dependencies_and_cwd() {
    use sujinn_proto::methods::BotResult;

    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;

    let read_only = request(
        &mut ws,
        1,
        BOTS_CREATE,
        json!({
            "name": "审阅者",
            "role": "只读审阅",
            "prompt": "你只做审阅，不写文件。",
            "backend": "stub",
            "permission": "read-only",
        }),
    )
    .await;
    let read_only: BotResult = serde_json::from_value(read_only.r.unwrap()).unwrap();
    let writer = request(
        &mut ws,
        2,
        BOTS_CREATE,
        json!({
            "name": "实现者",
            "role": "写代码",
            "prompt": "你负责写代码。",
            "backend": "stub",
            "permission": "write",
        }),
    )
    .await;
    let writer: BotResult = serde_json::from_value(writer.r.unwrap()).unwrap();

    let cwd = project.path().to_str().unwrap();
    let create = |subtasks: Value, cwd: String| {
        json!({
            "title": "t",
            "goal": "g",
            "spec": "s",
            "cwd": cwd,
            "complexity": "simple",
            "subtasks": subtasks,
        })
    };

    // 只读 Bot 不能跑 write 子任务。
    let bad = request(
        &mut ws,
        3,
        TASKS_CREATE,
        create(
            json!([{
                "title": "写", "description": "d", "acceptance": "a",
                "bot_id": read_only.bot.id, "kind": "write"
            }]),
            cwd.to_string(),
        ),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // 依赖只能指向前面的子任务。
    let bad = request(
        &mut ws,
        4,
        TASKS_CREATE,
        create(
            json!([
                { "title": "一", "description": "d", "acceptance": "a", "bot_id": writer.bot.id, "depends_on": [1] },
                { "title": "二", "description": "d", "acceptance": "a", "bot_id": writer.bot.id }
            ]),
            cwd.to_string(),
        ),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // 不存在的 Bot。
    let bad = request(
        &mut ws,
        5,
        TASKS_CREATE,
        create(
            json!([{ "title": "一", "description": "d", "acceptance": "a", "bot_id": "nope" }]),
            cwd.to_string(),
        ),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // 工作区必须是存在的绝对目录。
    let bad = request(
        &mut ws,
        6,
        TASKS_CREATE,
        create(
            json!([{ "title": "一", "description": "d", "acceptance": "a", "bot_id": writer.bot.id }]),
            "relative/path".to_string(),
        ),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // 重名 Bot 被拒。
    let duplicate = request(
        &mut ws,
        7,
        BOTS_CREATE,
        json!({
            "name": "实现者",
            "role": "另一个",
            "prompt": "p",
            "backend": "stub",
        }),
    )
    .await;
    assert_eq!(duplicate.e.unwrap().code, "invalid_params");

    // 只读 Bot 可以跑 read 子任务；没有依赖的任务正常进入调度。
    let ok = request(
        &mut ws,
        8,
        TASKS_CREATE,
        create(
            json!([{ "title": "审阅", "description": "d", "acceptance": "a", "bot_id": read_only.bot.id }]),
            cwd.to_string(),
        ),
    )
    .await;
    assert!(ok.ok, "{ok:?}");
    let created: sujinn_proto::methods::TaskCreateResult =
        serde_json::from_value(ok.r.unwrap()).unwrap();
    assert_eq!(created.subtasks[0].kind, "read");
    // 只读子任务也会被执行；等它进入待验收。
    let detail = wait_for_subtask_status(&mut ws, &created.task.id, "awaiting_review").await;
    assert_eq!(detail.subtasks[0].status, "awaiting_review");
}

#[tokio::test]
async fn task_plan_must_match_its_complexity_budget() {
    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let writer_a = create_stub_bot(&mut ws, 1, "写手甲", "write").await;
    let writer_b = create_stub_bot(&mut ws, 2, "写手乙", "write").await;
    let cwd = project.path().to_str().unwrap();
    let sub = |bot_id: &str| {
        json!({
            "title": "做一步",
            "description": "d",
            "acceptance": "a",
            "bot_id": bot_id,
        })
    };
    let create = |complexity: &str, subtasks: Value| {
        json!({
            "title": "t",
            "goal": "g",
            "spec": "s",
            "cwd": cwd,
            "complexity": complexity,
            "subtasks": subtasks,
        })
    };

    // simple 只能用 1 个 Bot。
    let bad = request(
        &mut ws,
        3,
        TASKS_CREATE,
        create("simple", json!([sub(&writer_a.id), sub(&writer_b.id)])),
    )
    .await;
    let error = bad.e.expect("simple with two bots must be refused");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("at most 1 bots"), "{error:?}");

    // simple 最多 2 个子任务。
    let bad = request(
        &mut ws,
        4,
        TASKS_CREATE,
        create(
            "simple",
            json!([sub(&writer_a.id), sub(&writer_a.id), sub(&writer_a.id)]),
        ),
    )
    .await;
    let error = bad.e.expect("simple with three subtasks must be refused");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("1–2 subtasks"), "{error:?}");

    // moderate 至少 3 个子任务。
    let bad = request(
        &mut ws,
        5,
        TASKS_CREATE,
        create("moderate", json!([sub(&writer_a.id)])),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // complex 至少 5 个子任务。
    let bad = request(
        &mut ws,
        6,
        TASKS_CREATE,
        create(
            "complex",
            json!([
                sub(&writer_a.id),
                sub(&writer_a.id),
                sub(&writer_a.id),
                sub(&writer_a.id)
            ]),
        ),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // 未知复杂度。
    let bad = request(
        &mut ws,
        7,
        TASKS_CREATE,
        create("epic", json!([sub(&writer_a.id)])),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    // simple 的两个子任务 + 一个 Bot 合法。
    let ok = request(
        &mut ws,
        8,
        TASKS_CREATE,
        create("simple", json!([sub(&writer_a.id), sub(&writer_a.id)])),
    )
    .await;
    assert!(ok.ok, "{ok:?}");

    // 旧客户端不带 complexity：只按全局硬上限校验。
    let legacy = request(
        &mut ws,
        9,
        TASKS_CREATE,
        json!({
            "title": "旧客户端",
            "goal": "g",
            "spec": "s",
            "cwd": cwd,
            "subtasks": [
                sub(&writer_a.id),
                sub(&writer_a.id),
                sub(&writer_a.id),
            ],
        }),
    )
    .await;
    assert!(legacy.ok, "{legacy:?}");
}

#[tokio::test]
async fn update_plan_replaces_unfinished_work_and_keeps_accepted_subtasks() {
    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let cwd = project.path().to_str().unwrap();
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "两步走",
            "goal": "g",
            "spec": "# 初始规格",
            "cwd": cwd,
            "complexity": "simple",
            "subtasks": [{
                "title": "第一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    let first = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &task_id, &first, "awaiting_review").await;
    let accepted = request(&mut ws, 3, SUBTASKS_ACCEPT, json!({ "subtask_id": first })).await;
    assert!(accepted.ok);
    let detail = request(&mut ws, 4, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");

    // 已完成的任务重新规划：已完成子任务保留，新子任务进入调度。
    let updated = request(
        &mut ws,
        5,
        TASKS_UPDATE_PLAN,
        json!({
            "task_id": task_id,
            "subtasks": [{
                "title": "第二步",
                "description": "d2",
                "acceptance": "a2",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(updated.ok, "{updated:?}");
    let detail: TaskDetail = serde_json::from_value(updated.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "active");
    assert_eq!(detail.subtasks.len(), 2);
    assert_eq!(detail.subtasks[0].id, first);
    assert_eq!(detail.subtasks[0].status, "done");
    let second = detail.subtasks[1].id.clone();
    assert_eq!(detail.subtasks[1].title, "第二步");
    wait_for_one_subtask(&mut ws, &task_id, &second, "awaiting_review").await;
    let accepted = request(&mut ws, 6, SUBTASKS_ACCEPT, json!({ "subtask_id": second })).await;
    assert!(accepted.ok);
    let detail = request(&mut ws, 7, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");

    // 只改 spec 不会改变任务状态，也会写到磁盘。
    let spec_updated = request(
        &mut ws,
        8,
        TASKS_UPDATE_PLAN,
        json!({ "task_id": task_id, "spec": "# 新规格\n- 更严格" }),
    )
    .await;
    assert!(spec_updated.ok, "{spec_updated:?}");
    let detail: TaskDetail = serde_json::from_value(spec_updated.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");
    assert_eq!(detail.task.spec.as_deref(), Some("# 新规格\n- 更严格"));
    assert_eq!(
        std::fs::read_to_string(server.home.join("tasks").join(&task_id).join("spec.md")).unwrap(),
        "# 新规格\n- 更严格"
    );
}

#[tokio::test]
async fn pausing_interrupts_and_resuming_retries_with_the_same_session() {
    let home = tempfile::tempdir().unwrap();
    // 只允许一次尝试：如果没有续接上暂停前的会话，恢复后的重试会直接失败。
    configure_home(home.path(), &[("limits.max_attempts", "1")]);
    let server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_DELAY_MS", "3000"),
            ("SUJINN_STUB_FAIL_IF_NEW", "1"),
        ],
    );
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let cwd = project.path().to_str().unwrap();
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "会暂停的任务",
            "goal": "g",
            "spec": "s",
            "cwd": cwd,
            "complexity": "simple",
            "subtasks": [{
                "title": "写点东西",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    wait_for_subtask_status(&mut ws, &task_id, "running").await;

    // 运行中不能重规划。
    let bad = request(
        &mut ws,
        3,
        TASKS_UPDATE_PLAN,
        json!({ "task_id": task_id, "subtasks": [{
            "title": "另一个",
            "description": "d",
            "acceptance": "a",
            "bot_id": bot.id,
        }] }),
    )
    .await;
    assert_eq!(bad.e.unwrap().code, "invalid_params");

    let paused = request(&mut ws, 4, TASKS_PAUSE, json!({ "task_id": task_id })).await;
    assert!(paused.ok, "{paused:?}");
    let paused: TaskDetail = serde_json::from_value(paused.r.unwrap()).unwrap();
    assert_eq!(paused.task.status, "paused");
    assert_eq!(paused.subtasks[0].status, "interrupted");
    assert!(
        paused.subtasks[0]
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("暂停")
    );

    // worker 取消是异步的：等它停稳再恢复。正常情况下这一步很快。
    let mut resumed = None;
    for _ in 0..100 {
        let response = request(&mut ws, 5, TASKS_RESUME, json!({ "task_id": task_id })).await;
        if response.ok {
            resumed = Some(serde_json::from_value::<TaskDetail>(response.r.unwrap()).unwrap());
            break;
        }
        let error = response.e.unwrap();
        assert_eq!(error.code, "invalid_params");
        assert!(error.message.contains("still stopping"), "{error:?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let resumed = resumed.expect("workers should stop quickly after pause");
    assert_eq!(resumed.task.status, "active");
    assert_eq!(resumed.subtasks[0].status, "ready");
    // 续接暂停前的会话后，stub 这次不会失败。
    let detail = wait_for_subtask_status(&mut ws, &task_id, "awaiting_review").await;
    assert!(
        detail.subtasks[0]
            .result
            .as_deref()
            .unwrap_or("")
            .contains("已执行子任务"),
        "{detail:?}"
    );
}

#[tokio::test]
async fn a_failed_attempt_is_retried_automatically_with_the_same_session() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_FAIL_IF_NEW", "1")]);
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "先失败再成功",
            "goal": "g",
            "spec": "s",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    // 第一次在新会话里失败，自动重试续接该会话后成功。
    let detail = wait_for_subtask_status(&mut ws, &created.task.id, "awaiting_review").await;
    assert_eq!(detail.subtasks[0].status, "awaiting_review");
    assert!(
        detail.subtasks[0]
            .result
            .as_deref()
            .unwrap_or("")
            .contains("已执行子任务")
    );
}

#[tokio::test]
async fn a_subtask_that_keeps_failing_fails_the_task() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_FAIL", "1")]);
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "一直失败",
            "goal": "g",
            "spec": "s",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let detail = wait_for_subtask_status(&mut ws, &created.task.id, "failed").await;
    assert_eq!(detail.task.status, "failed");
    assert!(
        detail.subtasks[0]
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("stub failure"),
        "{detail:?}"
    );
}

#[tokio::test]
async fn cancelling_a_task_cancels_unfinished_subtasks_for_good() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_DELAY_MS", "3000")]);
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "要取消的任务",
            "goal": "g",
            "spec": "s",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    wait_for_subtask_status(&mut ws, &task_id, "running").await;
    let cancelled = request(&mut ws, 3, TASKS_CANCEL, json!({ "task_id": task_id })).await;
    assert!(cancelled.ok, "{cancelled:?}");
    let cancelled: TaskDetail = serde_json::from_value(cancelled.r.unwrap()).unwrap();
    assert_eq!(cancelled.task.status, "cancelled");
    assert_eq!(cancelled.subtasks[0].status, "cancelled");

    // 取消后不能恢复、重试或重规划。
    for (id, method, params) in [
        (4, TASKS_RESUME, json!({ "task_id": task_id })),
        (
            5,
            SUBTASKS_RETRY,
            json!({ "subtask_id": created.subtasks[0].id }),
        ),
        (
            6,
            TASKS_UPDATE_PLAN,
            json!({ "task_id": task_id, "spec": "新规格" }),
        ),
    ] {
        let response = request(&mut ws, id, method, params).await;
        assert_eq!(response.e.unwrap().code, "invalid_params");
    }

    tokio::time::sleep(Duration::from_millis(200)).await;
    let detail = request(&mut ws, 7, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.subtasks[0].status, "cancelled");
}

#[tokio::test]
async fn a_restart_marks_running_work_as_interrupted_and_it_can_be_retried() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let mut server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_DELAY_MS", "6000")]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = request(
        &mut ws,
        2,
        TASKS_CREATE,
        json!({
            "title": "重启前在跑的任务",
            "goal": "g",
            "spec": "s",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "simple",
            "subtasks": [{
                "title": "一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    wait_for_subtask_status(&mut ws, &task_id, "running").await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let _ = server.child.kill();
    let _ = server.child.wait();
    drop(ws);

    let server = Server::start_in(home.path());
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let detail = request(&mut ws, 3, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "active");
    assert_eq!(detail.subtasks[0].status, "interrupted");
    assert!(
        detail.subtasks[0]
            .last_error
            .as_deref()
            .unwrap_or("")
            .contains("restarted"),
        "{detail:?}"
    );

    // 重启后由主 Bot（或这里的测试）重试这个被中断的子任务。
    let retried = request(
        &mut ws,
        4,
        SUBTASKS_RETRY,
        json!({ "subtask_id": detail.subtasks[0].id }),
    )
    .await;
    assert!(retried.ok, "{retried:?}");
    let detail = wait_for_subtask_status(&mut ws, &task_id, "awaiting_review").await;
    assert_eq!(detail.subtasks[0].status, "awaiting_review");
}

#[tokio::test]
async fn idempotent_bot_and_task_creation_do_not_duplicate_work() {
    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let mut conn = UnixConn::connect(&server).await;

    let bot_params = json!({
        "name": "幂等 Bot",
        "role": "执行任务",
        "prompt": "按子任务要求完成工作。",
        "backend": "stub",
        "permission": "write",
    });
    conn.write(&request_text_idem(
        1,
        BOTS_CREATE,
        bot_params.clone(),
        "bot-key",
    ))
    .await;
    let first = match conn.read().await {
        Frame::Res(response) => response,
        other => panic!("expected a response, got {other:?}"),
    };
    assert!(first.ok, "{first:?}");
    conn.write(&request_text_idem(2, BOTS_CREATE, bot_params, "bot-key"))
        .await;
    let second = match conn.read().await {
        Frame::Res(response) => response,
        other => panic!("expected a response, got {other:?}"),
    };
    assert_eq!(first.r, second.r);
    let first_bot: BotResult = serde_json::from_value(first.r.unwrap()).unwrap();
    let listed = conn.request(3, BOTS_LIST, Value::Null).await;
    let listed: BotListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.bots.len(), 1);
    assert_eq!(listed.bots[0].id, first_bot.bot.id);

    let task_params = json!({
        "title": "幂等任务",
        "goal": "g",
        "spec": "s",
        "cwd": project.path().to_str().unwrap(),
        "complexity": "simple",
        "subtasks": [{
            "title": "一步",
            "description": "d",
            "acceptance": "a",
            "bot_id": first_bot.bot.id,
        }],
    });
    conn.write(&request_text_idem(
        4,
        TASKS_CREATE,
        task_params.clone(),
        "task-key",
    ))
    .await;
    let first = match conn.read().await {
        Frame::Res(response) => response,
        other => panic!("expected a response, got {other:?}"),
    };
    assert!(first.ok, "{first:?}");
    conn.write(&request_text_idem(5, TASKS_CREATE, task_params, "task-key"))
        .await;
    let second = match conn.read().await {
        Frame::Res(response) => response,
        other => panic!("expected a response, got {other:?}"),
    };
    assert_eq!(first.r, second.r);
    let first_task: TaskCreateResult = serde_json::from_value(first.r.unwrap()).unwrap();
    let listed = conn.request(6, TASKS_LIST, Value::Null).await;
    let listed: TaskListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(listed.tasks[0].id, first_task.task.id);
}

#[tokio::test]
async fn a_two_bot_team_completes_a_dependent_task() {
    let server = Server::start();
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let writer = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let reviewer = create_stub_bot(&mut ws, 2, "审阅者", "read-only").await;
    let created = request(
        &mut ws,
        3,
        TASKS_CREATE,
        json!({
            "title": "实现并审阅",
            "goal": "写一个功能并检查",
            "spec": "# 规格",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "moderate",
            "subtasks": [
                {
                    "title": "实现",
                    "description": "写代码",
                    "acceptance": "能编译",
                    "bot_id": writer.id,
                    "kind": "write",
                },
                {
                    "title": "审阅",
                    "description": "检查实现",
                    "acceptance": "没有明显问题",
                    "bot_id": reviewer.id,
                    "kind": "read",
                    "depends_on": [0],
                },
                {
                    "title": "修复审阅意见",
                    "description": "按审阅意见修改",
                    "acceptance": "意见都处理完",
                    "bot_id": writer.id,
                    "kind": "write",
                    "depends_on": [1],
                }
            ],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    let ids: Vec<String> = created.subtasks.iter().map(|sub| sub.id.clone()).collect();

    let detail = wait_for_one_subtask(&mut ws, &task_id, &ids[0], "awaiting_review").await;
    assert_eq!(detail.subtasks[1].status, "pending");
    let accepted = request(&mut ws, 4, SUBTASKS_ACCEPT, json!({ "subtask_id": ids[0] })).await;
    assert!(accepted.ok, "{accepted:?}");

    let detail = wait_for_one_subtask(&mut ws, &task_id, &ids[1], "awaiting_review").await;
    assert_eq!(detail.subtasks[0].status, "done");
    assert_eq!(detail.subtasks[2].status, "pending");
    let accepted = request(&mut ws, 5, SUBTASKS_ACCEPT, json!({ "subtask_id": ids[1] })).await;
    assert!(accepted.ok, "{accepted:?}");

    wait_for_one_subtask(&mut ws, &task_id, &ids[2], "awaiting_review").await;
    let accepted = request(&mut ws, 6, SUBTASKS_ACCEPT, json!({ "subtask_id": ids[2] })).await;
    assert!(accepted.ok, "{accepted:?}");
    let detail = request(&mut ws, 7, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");
    assert!(detail.subtasks.iter().all(|sub| sub.status == "done"));
}

#[tokio::test]
async fn only_one_write_subtask_runs_per_task() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_DELAY_MS", "400")]);
    let project = tempfile::tempdir().unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let writer_a = create_stub_bot(&mut ws, 1, "写手甲", "write").await;
    let writer_b = create_stub_bot(&mut ws, 2, "写手乙", "write").await;
    let created = request(
        &mut ws,
        3,
        TASKS_CREATE,
        json!({
            "title": "三个写子任务",
            "goal": "g",
            "spec": "s",
            "cwd": project.path().to_str().unwrap(),
            "complexity": "moderate",
            "subtasks": [
                { "title": "一", "description": "d", "acceptance": "a", "bot_id": writer_a.id },
                { "title": "二", "description": "d", "acceptance": "a", "bot_id": writer_b.id },
                { "title": "三", "description": "d", "acceptance": "a", "bot_id": writer_a.id }
            ],
        }),
    )
    .await;
    assert!(created.ok, "{created:?}");
    let created: TaskCreateResult = serde_json::from_value(created.r.unwrap()).unwrap();
    let task_id = created.task.id.clone();
    for _ in 0..200 {
        let detail = request(&mut ws, 4, TASKS_GET, json!({ "task_id": task_id })).await;
        let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
        let running = detail
            .subtasks
            .iter()
            .filter(|sub| sub.status == "running")
            .count();
        assert!(
            running <= 1,
            "more than one write worker is running: {detail:?}"
        );
        if running == 1 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let detail = request(&mut ws, 5, TASKS_GET, json!({ "task_id": task_id })).await;
            let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
            let running = detail
                .subtasks
                .iter()
                .filter(|sub| sub.status == "running")
                .count();
            assert_eq!(
                running, 1,
                "the single writer stopped too early: {detail:?}"
            );
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no subtask started running");
}

#[tokio::test]
async fn git_tasks_run_in_a_worktree_and_merge_into_the_base_branch() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    let server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_WRITE_FILE", "feature.txt"),
            ("SUJINN_STUB_WRITE_CONTENT", "from the worker\n"),
        ],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "加一个功能").await;
    let task = created.task.clone();
    assert!(
        task.project_id.is_some(),
        "a git task must be attached to a project: {task:?}"
    );
    let branch = task.branch.clone().expect("a git task has a branch");
    let worktree = PathBuf::from(
        task.worktree_path
            .clone()
            .expect("a git task has a worktree"),
    );
    assert!(worktree.is_dir());
    assert_ne!(
        worktree.canonicalize().unwrap(),
        project.path().canonicalize().unwrap()
    );
    assert!(worktree.join(".sujinn/spec.md").is_file());
    assert!(!project.path().join("feature.txt").exists());

    let subtask_id = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &task.id, &subtask_id, "awaiting_review").await;
    assert!(
        worktree.join("feature.txt").is_file(),
        "the worker must write inside the worktree"
    );
    assert!(!project.path().join("feature.txt").exists());

    let accepted = request(
        &mut ws,
        3,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": subtask_id }),
    )
    .await;
    assert!(accepted.ok, "{accepted:?}");
    let accepted: SubtaskResult = serde_json::from_value(accepted.r.unwrap()).unwrap();
    let task_after = accepted.task.expect("accept returns the task");
    assert_eq!(task_after.status, "awaiting_merge");
    assert_eq!(
        task_after.worktree_path.as_deref(),
        Some(worktree.to_str().unwrap())
    );
    assert_eq!(
        git_ok(&worktree, &["status", "--porcelain"]),
        "",
        "the worktree should be clean after the automatic commit"
    );
    assert_ne!(
        git_ok(&worktree, &["rev-parse", "HEAD"]),
        task_after.base_commit.clone().unwrap()
    );

    let diff = request(&mut ws, 4, TASKS_DIFF, json!({ "task_id": task.id })).await;
    assert!(diff.ok, "{diff:?}");
    let diff: TaskDiffResult = serde_json::from_value(diff.r.unwrap()).unwrap();
    assert!(
        diff.files.iter().any(|file| file.path == "feature.txt"),
        "{diff:?}"
    );
    assert!(diff.diff_stat.contains("feature.txt"), "{diff:?}");
    assert!(
        !diff.files.iter().any(|file| file.path.contains(".sujinn")),
        "spec metadata must not enter the task commit: {diff:?}"
    );
    assert!(!diff.commits.is_empty(), "{diff:?}");

    // 主检出不干净时不能合并。
    std::fs::write(project.path().join("dirty.txt"), "dirty\n").unwrap();
    let dirty = request(
        &mut ws,
        5,
        TASKS_MERGE,
        json!({ "task_id": task.id, "action": "merge" }),
    )
    .await;
    let error = dirty.e.expect("a dirty main checkout must be refused");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("not clean"), "{error:?}");
    let detail = request(&mut ws, 6, TASKS_GET, json!({ "task_id": task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "awaiting_merge");
    std::fs::remove_file(project.path().join("dirty.txt")).unwrap();

    let merged = request(
        &mut ws,
        7,
        TASKS_MERGE,
        json!({ "task_id": task.id, "action": "merge" }),
    )
    .await;
    assert!(merged.ok, "{merged:?}");
    let merged: TaskMergeResult = serde_json::from_value(merged.r.unwrap()).unwrap();
    assert!(merged.merged);
    assert_eq!(merged.action, "merge");
    assert_eq!(merged.task.status, "done");
    assert!(merged.task.merged_at.is_some());
    assert!(merged.task.worktree_path.is_none());
    assert_eq!(merged.task.branch.as_deref(), Some(branch.as_str()));
    assert!(!worktree.exists());
    assert_eq!(
        std::fs::read_to_string(project.path().join("feature.txt")).unwrap(),
        "from the worker\n"
    );
    assert!(git_branch_exists(project.path(), &branch));
    assert_eq!(git_ok(project.path(), &["status", "--porcelain"]), "");

    // 合并后的任务不能在原 worktree 上返工或重规划，要新建任务。
    let retry = request(
        &mut ws,
        8,
        SUBTASKS_RETRY,
        json!({ "subtask_id": subtask_id }),
    )
    .await;
    let error = retry.e.expect("retry after merge must be refused");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("worktree"), "{error:?}");
    let replan = request(
        &mut ws,
        9,
        TASKS_UPDATE_PLAN,
        json!({
            "task_id": task.id,
            "subtasks": [{
                "title": "再一步",
                "description": "d",
                "acceptance": "a",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert_eq!(replan.e.unwrap().code, "invalid_params");
}

#[tokio::test]
async fn project_configuration_shares_ignored_paths_with_the_worktree() {
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    std::fs::write(project.path().join(".gitignore"), "vendor/\n.env\n").unwrap();
    git_ok(project.path(), &["add", ".gitignore"]);
    git_ok(
        project.path(),
        &["commit", "-q", "-m", "ignore local files"],
    );
    std::fs::create_dir_all(project.path().join("vendor")).unwrap();
    std::fs::write(project.path().join("vendor/local.txt"), "shared\n").unwrap();
    std::fs::write(project.path().join(".env"), "SECRET=1\n").unwrap();

    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let added = request(
        &mut ws,
        1,
        PROJECTS_ADD,
        json!({ "path": project.path(), "name": "测试仓库" }),
    )
    .await;
    assert!(added.ok, "{added:?}");
    let added: ProjectResult = serde_json::from_value(added.r.unwrap()).unwrap();
    let project_id = added.project.id.clone();
    assert_eq!(added.project.kind, "git");
    assert_eq!(added.project.name, "测试仓库");
    assert!(added.project.repo_root.is_some());

    let configured = request(
        &mut ws,
        2,
        PROJECTS_CONFIGURE,
        json!({
            "project_id": project_id,
            "base_ref": "main",
            "shared_dirs": ["vendor"],
            "copy_files": [".env"],
        }),
    )
    .await;
    assert!(configured.ok, "{configured:?}");
    let configured: ProjectResult = serde_json::from_value(configured.r.unwrap()).unwrap();
    assert_eq!(configured.project.base_ref.as_deref(), Some("main"));
    assert_eq!(configured.project.shared_dirs, vec!["vendor"]);
    assert_eq!(configured.project.copy_files, vec![".env"]);

    let not_ignored = request(
        &mut ws,
        3,
        PROJECTS_CONFIGURE,
        json!({ "project_id": project_id, "shared_dirs": ["base.txt"] }),
    )
    .await;
    let error = not_ignored.e.expect("a tracked path must be refused");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("ignored"), "{error:?}");
    let escape = request(
        &mut ws,
        4,
        PROJECTS_CONFIGURE,
        json!({ "project_id": project_id, "copy_files": ["../outside"] }),
    )
    .await;
    assert_eq!(escape.e.unwrap().code, "invalid_params");

    let bot = create_stub_bot(&mut ws, 5, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 6, &bot.id, project.path(), "共享文件").await;
    assert_eq!(
        created.task.project_id.as_deref(),
        Some(project_id.as_str())
    );
    assert_eq!(created.task.base_ref.as_deref(), Some("main"));
    assert_eq!(created.task.base_branch.as_deref(), Some("main"));
    let worktree = PathBuf::from(created.task.worktree_path.unwrap());
    let link = worktree.join("vendor");
    assert!(
        std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        std::fs::read_to_string(link.join("local.txt")).unwrap(),
        "shared\n"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join(".env")).unwrap(),
        "SECRET=1\n"
    );
    assert_eq!(
        git_ok(&worktree, &["status", "--porcelain"]),
        "",
        "shared and copied paths must stay ignored"
    );
    let listed = request(&mut ws, 7, PROJECTS_LIST, Value::Null).await;
    let listed: ProjectListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.projects.len(), 1);
    assert_eq!(listed.projects[0].id, project_id);
}

#[tokio::test]
async fn keep_and_discard_actions_remove_worktrees_and_choose_branch_retention() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    let server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_WRITE_FILE", "artifact.txt"),
            ("SUJINN_STUB_WRITE_CONTENT", "artifact\n"),
        ],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;

    // keep：worktree 删除、分支保留、不合并。
    let first = create_simple_task(&mut ws, 2, &bot.id, project.path(), "保留分支").await;
    let first_branch = first.task.branch.clone().unwrap();
    let first_worktree = PathBuf::from(first.task.worktree_path.clone().unwrap());
    let first_sub = first.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &first.task.id, &first_sub, "awaiting_review").await;
    let accepted = request(
        &mut ws,
        3,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": first_sub }),
    )
    .await;
    assert!(accepted.ok, "{accepted:?}");
    let kept = request(
        &mut ws,
        4,
        TASKS_MERGE,
        json!({ "task_id": first.task.id, "action": "keep" }),
    )
    .await;
    assert!(kept.ok, "{kept:?}");
    let kept: TaskMergeResult = serde_json::from_value(kept.r.unwrap()).unwrap();
    assert!(!kept.merged);
    assert_eq!(kept.task.status, "done");
    assert!(kept.task.merged_at.is_none());
    assert!(kept.task.worktree_path.is_none());
    assert!(!first_worktree.exists());
    assert!(git_branch_exists(project.path(), &first_branch));
    assert!(!project.path().join("artifact.txt").exists());

    // discard：worktree 和分支都删除。
    let second = create_simple_task(&mut ws, 5, &bot.id, project.path(), "丢弃分支").await;
    let second_branch = second.task.branch.clone().unwrap();
    let second_worktree = PathBuf::from(second.task.worktree_path.clone().unwrap());
    let second_sub = second.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &second.task.id, &second_sub, "awaiting_review").await;
    let accepted = request(
        &mut ws,
        6,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": second_sub }),
    )
    .await;
    assert!(accepted.ok, "{accepted:?}");
    let discarded = request(
        &mut ws,
        7,
        TASKS_MERGE,
        json!({ "task_id": second.task.id, "action": "discard" }),
    )
    .await;
    assert!(discarded.ok, "{discarded:?}");
    let discarded: TaskMergeResult = serde_json::from_value(discarded.r.unwrap()).unwrap();
    assert!(!discarded.merged);
    assert_eq!(discarded.task.status, "cancelled");
    assert!(discarded.task.branch_deleted_at.is_some());
    assert!(discarded.task.worktree_path.is_none());
    assert!(!second_worktree.exists());
    assert!(!git_branch_exists(project.path(), &second_branch));
    assert!(!project.path().join("artifact.txt").exists());
}

#[tokio::test]
async fn merge_conflict_pauses_the_task_and_leaves_the_main_checkout_clean() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    let server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_WRITE_FILE", "conflict.txt"),
            ("SUJINN_STUB_WRITE_CONTENT", "task side\n"),
        ],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "冲突任务").await;
    let branch = created.task.branch.clone().unwrap();
    let worktree = PathBuf::from(created.task.worktree_path.clone().unwrap());
    let sub = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &created.task.id, &sub, "awaiting_review").await;
    let accepted = request(&mut ws, 3, SUBTASKS_ACCEPT, json!({ "subtask_id": sub })).await;
    assert!(accepted.ok, "{accepted:?}");

    std::fs::write(project.path().join("conflict.txt"), "main side\n").unwrap();
    git_ok(project.path(), &["add", "conflict.txt"]);
    git_ok(project.path(), &["commit", "-q", "-m", "main side"]);
    let conflict = request(
        &mut ws,
        4,
        TASKS_MERGE,
        json!({ "task_id": created.task.id, "action": "merge" }),
    )
    .await;
    let error = conflict.e.expect("the merge should conflict");
    assert_eq!(error.code, "merge_conflict");
    assert!(error.message.contains("paused"), "{error:?}");
    let detail = request(&mut ws, 5, TASKS_GET, json!({ "task_id": created.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "paused");
    assert!(
        detail
            .task
            .merge_error
            .as_deref()
            .unwrap_or("")
            .contains("conflict"),
        "{detail:?}"
    );
    assert!(worktree.is_dir());
    assert!(git_branch_exists(project.path(), &branch));
    assert_eq!(git_ok(project.path(), &["status", "--porcelain"]), "");
    assert_eq!(
        std::fs::read_to_string(project.path().join("conflict.txt")).unwrap(),
        "main side\n"
    );

    let discarded = request(
        &mut ws,
        6,
        TASKS_MERGE,
        json!({ "task_id": created.task.id, "action": "discard" }),
    )
    .await;
    assert!(discarded.ok, "{discarded:?}");
    let discarded: TaskMergeResult = serde_json::from_value(discarded.r.unwrap()).unwrap();
    assert_eq!(discarded.task.status, "cancelled");
    assert!(!worktree.exists());
    assert!(!git_branch_exists(project.path(), &branch));
}

#[tokio::test]
async fn merged_branches_are_cleaned_up_after_cleanup_days() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    configure_home(home.path(), &[("workspace.cleanup_days", "0")]);
    let mut server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_WRITE_FILE", "feature.txt"),
            ("SUJINN_STUB_WRITE_CONTENT", "feature\n"),
        ],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "清理分支").await;
    let task_id = created.task.id.clone();
    let branch = created.task.branch.clone().unwrap();
    let sub = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &task_id, &sub, "awaiting_review").await;
    let accepted = request(&mut ws, 3, SUBTASKS_ACCEPT, json!({ "subtask_id": sub })).await;
    assert!(accepted.ok, "{accepted:?}");
    let merged = request(
        &mut ws,
        4,
        TASKS_MERGE,
        json!({ "task_id": task_id, "action": "merge" }),
    )
    .await;
    assert!(merged.ok, "{merged:?}");
    assert!(git_branch_exists(project.path(), &branch));
    let _ = server.child.kill();
    let _ = server.child.wait();
    drop(ws);

    // 重新启动会运行合并分支的清理（cleanup_days=0）。
    let server = Server::start_in(home.path());
    assert!(!git_branch_exists(project.path(), &branch));
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let detail = request(&mut ws, 5, TASKS_GET, json!({ "task_id": task_id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert!(detail.task.branch_deleted_at.is_some(), "{detail:?}");
    assert_eq!(detail.task.status, "done");
}

#[tokio::test]
async fn task_base_ref_is_used_and_merge_requires_that_branch_checked_out() {
    let home = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    git_ok(project.path(), &["branch", "next"]);
    let server = Server::start_with(
        home.path(),
        &[],
        &[
            ("SUJINN_STUB_WRITE_FILE", "nextfile.txt"),
            ("SUJINN_STUB_WRITE_CONTENT", "next\n"),
        ],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let added = request(&mut ws, 1, PROJECTS_ADD, json!({ "path": project.path() })).await;
    assert!(added.ok, "{added:?}");
    let added: ProjectResult = serde_json::from_value(added.r.unwrap()).unwrap();
    let configured = request(
        &mut ws,
        2,
        PROJECTS_CONFIGURE,
        json!({ "project_id": added.project.id, "base_ref": "next" }),
    )
    .await;
    assert!(configured.ok, "{configured:?}");
    let bot = create_stub_bot(&mut ws, 3, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 4, &bot.id, project.path(), "从 next 切出").await;
    assert_eq!(created.task.base_ref.as_deref(), Some("next"));
    assert_eq!(created.task.base_branch.as_deref(), Some("next"));
    let sub = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &created.task.id, &sub, "awaiting_review").await;
    let accepted = request(&mut ws, 5, SUBTASKS_ACCEPT, json!({ "subtask_id": sub })).await;
    assert!(accepted.ok, "{accepted:?}");

    // 主检出还在 main 上，不能直接合并进 next。
    let refused = request(
        &mut ws,
        6,
        TASKS_MERGE,
        json!({ "task_id": created.task.id, "action": "merge" }),
    )
    .await;
    let error = refused
        .e
        .expect("merge must require the base branch checked out");
    assert_eq!(error.code, "invalid_params");
    assert!(error.message.contains("switch to `next`"), "{error:?}");
    let detail = request(&mut ws, 7, TASKS_GET, json!({ "task_id": created.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "awaiting_merge");

    git_ok(project.path(), &["checkout", "-q", "next"]);
    let merged = request(
        &mut ws,
        8,
        TASKS_MERGE,
        json!({ "task_id": created.task.id, "action": "merge" }),
    )
    .await;
    assert!(merged.ok, "{merged:?}");
    let merged: TaskMergeResult = serde_json::from_value(merged.r.unwrap()).unwrap();
    assert_eq!(merged.task.status, "done");
    assert_eq!(
        std::fs::read_to_string(project.path().join("nextfile.txt")).unwrap(),
        "next\n"
    );
}

// ── M5：六层记忆 ─────────────────────────────────────────────────────

#[tokio::test]
async fn memory_rpc_writes_recalls_lists_forgets_and_emits_events() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let (mut event_ws, _) = connect_ws(&server, &server.auth_token).await;
    let subscription = subscribe(&mut event_ws, 1, json!({ "since": 0 })).await;

    let written = request(
        &mut ws,
        2,
        MEMORY_WRITE,
        json!({ "key": "pref.reply_style", "value": "短回复" }),
    )
    .await;
    assert!(written.ok, "{written:?}");
    let written: MemoryWriteResult = serde_json::from_value(written.r.unwrap()).unwrap();
    assert_eq!(written.status, "created");
    assert_eq!(written.record.unwrap().source, "user_explicit");

    let invalid = request(
        &mut ws,
        3,
        MEMORY_WRITE,
        json!({ "key": "Not.a.key", "value": "x" }),
    )
    .await;
    assert!(
        invalid.ok,
        "a rejected write is a normal result: {invalid:?}"
    );
    let invalid: MemoryWriteResult = serde_json::from_value(invalid.r.unwrap()).unwrap();
    assert_eq!(invalid.status, "rejected");
    assert!(invalid.reason.is_some());

    let lesson = request(
        &mut ws,
        4,
        MEMORY_LESSONS_ADD,
        json!({
            "rule": "回答先给结论",
            "negative": "不要先铺垫",
            "category": "preference",
        }),
    )
    .await;
    let lesson: MemoryLessonResult = serde_json::from_value(lesson.r.unwrap()).unwrap();
    assert_eq!(lesson.status, "created");

    let recalled = request(&mut ws, 5, MEMORY_RECALL, json!({ "query": "回复 结论" })).await;
    let recalled: MemoryRecallResult = serde_json::from_value(recalled.r.unwrap()).unwrap();
    assert!(recalled.prompt.contains("pref.reply_style: 短回复"));
    assert!(recalled.prompt.contains("回答先给结论"));
    assert_eq!(recalled.semantic.len(), 1);
    assert_eq!(recalled.lessons.len(), 1);

    // 订阅者收到 memory.changed 事件。
    let mut changed = Vec::new();
    loop {
        match next_frame(&mut event_ws).await {
            Frame::Ev(event) => {
                if event.k == KIND_MEMORY_CHANGED {
                    changed.push(event);
                }
                if changed.len() >= 2 {
                    break;
                }
            }
            Frame::Res(_) => continue,
            other => panic!("unexpected frame: {other:?}"),
        }
    }
    assert!(changed.iter().any(|event| event.d["layer"] == "semantic"));
    assert!(changed.iter().any(|event| event.d["layer"] == "lesson"));
    let unsubscribed = request(
        &mut event_ws,
        9,
        EVENTS_UNSUBSCRIBE,
        json!({ "subscription_id": subscription.subscription_id }),
    )
    .await;
    assert!(unsubscribed.ok);

    let listed = request(
        &mut ws,
        6,
        MEMORY_LIST,
        json!({ "kind": "all", "limit": 10 }),
    )
    .await;
    let listed: MemoryListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.stats.semantic_count, 1);
    assert_eq!(listed.stats.lesson_count, 1);
    assert!(!listed.lessons.is_empty());

    let forgotten = request(
        &mut ws,
        7,
        MEMORY_FORGET,
        json!({ "key": "pref.reply_style" }),
    )
    .await;
    let forgotten: MemoryForgetResult = serde_json::from_value(forgotten.r.unwrap()).unwrap();
    assert_eq!(forgotten.count, 1);
    let after = request(&mut ws, 8, MEMORY_LIST, json!({ "kind": "semantic" })).await;
    let after: MemoryListResult = serde_json::from_value(after.r.unwrap()).unwrap();
    assert!(after.semantic.is_empty());

    let missing = request(&mut ws, 10, MEMORY_FORGET, json!({})).await;
    assert_eq!(missing.e.unwrap().code, "invalid_params");
}

#[tokio::test]
async fn lead_and_worker_prompts_include_memory() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let written = request(
        &mut ws,
        1,
        MEMORY_WRITE,
        json!({ "key": "pref.reply_style", "value": "短回复" }),
    )
    .await;
    assert!(written.ok, "{written:?}");

    // 主 Bot 首轮完整注入：stub 会把收到的提示词原样回显。
    let sent = request(&mut ws, 2, CHAT_SEND, json!({ "text": "你好" })).await;
    assert!(sent.ok, "{sent:?}");
    let messages = wait_for_messages(&mut ws, 3, 2).await;
    let reply = &messages[1].content;
    assert!(reply.contains("[Semantic Memory"), "{reply}");
    assert!(reply.contains("pref.reply_style: 短回复"), "{reply}");

    // 之后的轮次只带变化：事实没有变化，不再注入语义事实。
    let sent = request(&mut ws, 4, CHAT_SEND, json!({ "text": "再来一条" })).await;
    assert!(sent.ok, "{sent:?}");
    let messages = wait_for_messages(&mut ws, 5, 4).await;
    let later = &messages[3].content;
    assert!(later.contains("[Memory —"), "{later}");
    assert!(!later.contains("pref.reply_style"), "{later}");
    assert!(!later.contains("[User Preferences"), "{later}");

    // worker 子任务开始时会注入完整记忆。
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 6, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 7, &bot.id, project.path(), "加一个功能").await;
    let subtask_id = created.subtasks[0].id.clone();
    let detail =
        wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "awaiting_review").await;
    let result = detail.subtasks[0].result.as_deref().unwrap_or("");
    assert!(result.contains("[Semantic Memory"), "{result}");
    assert!(result.contains("pref.reply_style: 短回复"), "{result}");
}

#[tokio::test]
async fn memory_consolidation_writes_semantic_and_preferences_once() {
    let bin = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let script = bin.path().join("fake-dsh");
    std::fs::write(
        &script,
        r##"#!/bin/sh
cat > /dev/null
printf '%s\n' '{"preferences_update":"# User Preferences\n\n- 喜欢短回复","semantic":[{"key":"pref.reply_style","value":"短回复","confidence":0.9},{"key":"pref.low","value":"x","confidence":0.2}],"lessons":[{"rule":"不应该出现在 messages 模式","category":"tool"}]}'
"##,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let server = Server::start_with(
        home.path(),
        &[],
        &[("SUJINN_DSH_BIN", script.to_str().unwrap())],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let sent = request(&mut ws, 1, CHAT_SEND, json!({ "text": "以后都用短回复" })).await;
    assert!(sent.ok, "{sent:?}");
    wait_for_messages(&mut ws, 2, 2).await;

    let result = request(
        &mut ws,
        3,
        MEMORY_CONSOLIDATE,
        json!({ "mode": "messages" }),
    )
    .await;
    assert!(result.ok, "{result:?}");
    let result: MemoryConsolidateResult = serde_json::from_value(result.r.unwrap()).unwrap();
    assert!(result.ran, "{result:?}");
    assert_eq!(result.semantic_written, 1, "{result:?}");
    // messages 模式不写教训。
    assert_eq!(result.lessons_written, 0);

    let listed = request(&mut ws, 4, MEMORY_LIST, json!({ "kind": "all" })).await;
    let listed: MemoryListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.semantic.len(), 1);
    assert_eq!(listed.semantic[0].key, "pref.reply_style");
    assert!(listed.lessons.is_empty());
    assert!(
        listed
            .preferences
            .as_deref()
            .unwrap_or("")
            .contains("喜欢短回复")
    );
    let prefs = std::fs::read_to_string(server.home.join("memory/preferences.md")).unwrap();
    assert!(prefs.contains("喜欢短回复"), "{prefs}");

    // 游标已经推进：没有新消息时不会再跑。
    let again = request(
        &mut ws,
        5,
        MEMORY_CONSOLIDATE,
        json!({ "mode": "messages" }),
    )
    .await;
    assert!(again.ok, "{again:?}");
    let again: MemoryConsolidateResult = serde_json::from_value(again.r.unwrap()).unwrap();
    assert!(!again.ran, "{again:?}");
}

#[tokio::test]
async fn memory_consolidation_idle_writes_history_episodic_and_lessons() {
    let bin = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let script = bin.path().join("fake-dsh");
    std::fs::write(
        &script,
        r##"#!/bin/sh
cat > /dev/null
printf '%s\n' '{"history_entry":"讨论了记忆系统的层级和写入时机。","episodic":[{"text":"用户希望记忆写入在空闲时自动完成","tags":["memory"],"importance":0.8}],"lessons":[{"rule":"先给结论再展开","negative":"不要先铺垫","category":"preference"}]}'
"##,
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let server = Server::start_with(
        home.path(),
        &[],
        &[("SUJINN_DSH_BIN", script.to_str().unwrap())],
    );
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let sent = request(&mut ws, 1, CHAT_SEND, json!({ "text": "聊聊记忆系统" })).await;
    assert!(sent.ok, "{sent:?}");
    wait_for_messages(&mut ws, 2, 2).await;

    let result = request(&mut ws, 3, MEMORY_CONSOLIDATE, json!({ "mode": "idle" })).await;
    assert!(result.ok, "{result:?}");
    let result: MemoryConsolidateResult = serde_json::from_value(result.r.unwrap()).unwrap();
    assert!(result.ran, "{result:?}");
    assert_eq!(result.episodic_written, 1, "{result:?}");
    assert_eq!(result.lessons_written, 1, "{result:?}");
    assert_eq!(result.semantic_written, 0, "{result:?}");
    assert!(
        result
            .history_entry
            .as_deref()
            .unwrap_or("")
            .contains("记忆系统"),
        "{result:?}"
    );

    let listed = request(&mut ws, 4, MEMORY_LIST, json!({ "kind": "all" })).await;
    let listed: MemoryListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.stats.episodic_count, 1);
    assert_eq!(listed.stats.lesson_count, 1);
    assert!(listed.history.unwrap_or_default().contains("记忆系统"));
    assert_eq!(listed.lessons[0].rule, "先给结论再展开");
    assert_eq!(listed.lessons[0].negative.as_deref(), Some("不要先铺垫"));
    assert!(
        std::fs::read_dir(server.home.join("memory/history"))
            .unwrap()
            .count()
            >= 1
    );

    // 游标再次推进，没有新消息时不会再跑。
    let again = request(&mut ws, 5, MEMORY_CONSOLIDATE, json!({ "mode": "idle" })).await;
    let again: MemoryConsolidateResult = serde_json::from_value(again.r.unwrap()).unwrap();
    assert!(!again.ran, "{again:?}");
}

// ── M6：设置、审批、预算与停滞 ────────────────────────────────────────

async fn wait_for_approval(
    ws: &mut Ws,
    task_id: &str,
    kind: &str,
) -> sujinn_proto::methods::Approval {
    for i in 0..200 {
        let response = request(
            ws,
            3000 + i,
            APPROVALS_LIST,
            json!({ "status": "pending", "task_id": task_id }),
        )
        .await;
        let listed: ApprovalListResult = serde_json::from_value(response.r.unwrap()).unwrap();
        if let Some(approval) = listed.approvals.into_iter().find(|a| a.kind == kind) {
            return approval;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("no pending {kind} approval for task {task_id}");
}

#[tokio::test]
async fn settings_audit_secrets_and_backends_rpc() {
    let server = Server::start();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let (mut event_ws, _) = connect_ws(&server, &server.auth_token).await;
    let subscription = subscribe(&mut event_ws, 1, json!({ "since": 0 })).await;

    let got = request(
        &mut ws,
        1,
        SETTINGS_GET,
        json!({ "keys": ["approval.policy", "limits.max_attempts"] }),
    )
    .await;
    assert!(got.ok, "{got:?}");
    let got: SettingsGetResult = serde_json::from_value(got.r.unwrap()).unwrap();
    assert_eq!(got.settings.len(), 2);
    let policy = got
        .settings
        .iter()
        .find(|item| item.key == "approval.policy")
        .unwrap();
    assert_eq!(policy.value, "auto");
    assert_eq!(policy.default.as_deref(), Some("plan"));
    assert_eq!(policy.updated_by.as_deref(), Some("test"));
    let attempts = got
        .settings
        .iter()
        .find(|item| item.key == "limits.max_attempts")
        .unwrap();
    assert_eq!(attempts.value, "2");
    assert!(attempts.updated_at.is_none());

    let set = request(
        &mut ws,
        2,
        SETTINGS_SET,
        json!({ "key": "limits.max_attempts", "value": "3" }),
    )
    .await;
    assert!(set.ok, "{set:?}");
    let set: SettingsSetResult = serde_json::from_value(set.r.unwrap()).unwrap();
    assert_eq!(set.value.as_deref(), Some("3"));
    assert_eq!(set.default.as_deref(), Some("2"));

    let invalid = request(
        &mut ws,
        3,
        SETTINGS_SET,
        json!({ "key": "approval.policy", "value": "sometimes" }),
    )
    .await;
    assert_eq!(invalid.e.unwrap().code, "invalid_params");
    let unknown = request(
        &mut ws,
        4,
        SETTINGS_SET,
        json!({ "key": "nope.nothing", "value": "x" }),
    )
    .await;
    assert_eq!(unknown.e.unwrap().code, "invalid_params");

    // settings.changed 事件。
    let event = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match next_frame(&mut event_ws).await {
                Frame::Ev(event) if event.k == KIND_SETTINGS_CHANGED => return event,
                Frame::Ev(_) | Frame::Res(_) => continue,
                other => panic!("unexpected frame: {other:?}"),
            }
        }
    })
    .await
    .expect("settings.changed event");
    assert_eq!(event.d["key"], "limits.max_attempts");
    let unsubscribed = request(
        &mut event_ws,
        9,
        EVENTS_UNSUBSCRIBE,
        json!({ "subscription_id": subscription.subscription_id }),
    )
    .await;
    assert!(unsubscribed.ok);

    let restored = request(
        &mut ws,
        5,
        SETTINGS_SET,
        json!({ "key": "limits.max_attempts" }),
    )
    .await;
    let restored: SettingsSetResult = serde_json::from_value(restored.r.unwrap()).unwrap();
    assert_eq!(restored.value.as_deref(), Some("2"));
    assert_eq!(restored.previous.as_deref(), Some("3"));

    let audit = request(
        &mut ws,
        6,
        AUDIT_LIST,
        json!({ "action": "settings.set", "limit": 10 }),
    )
    .await;
    let audit: AuditListResult = serde_json::from_value(audit.r.unwrap()).unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|entry| entry.target.as_deref() == Some("limits.max_attempts"))
    );

    let secret_dir = server.home.join("secrets");
    std::fs::create_dir_all(&secret_dir).unwrap();
    std::fs::write(secret_dir.join("DEEPSEEK_API_KEY"), "sk-test").unwrap();
    let statuses = request(
        &mut ws,
        7,
        SECRETS_STATUS,
        json!({ "names": ["DEEPSEEK_API_KEY", "OTHER_KEY"] }),
    )
    .await;
    let statuses: SecretsStatusResult = serde_json::from_value(statuses.r.unwrap()).unwrap();
    assert_eq!(statuses.secrets[0].name, "DEEPSEEK_API_KEY");
    assert!(statuses.secrets[0].set);
    assert_eq!(statuses.secrets[0].source, "file");
    assert!(!statuses.secrets[1].set);
    // 响应里没有密钥值。
    assert!(!format!("{statuses:?}").contains("sk-test"));

    let backends = request(&mut ws, 8, BACKENDS_STATUS, Value::Null).await;
    let backends: BackendsStatusResult = serde_json::from_value(backends.r.unwrap()).unwrap();
    assert!(
        backends
            .backends
            .iter()
            .any(|b| b.id == "stub" && b.available)
    );
}

#[tokio::test]
async fn plan_approval_holds_tasks_in_draft_until_resolved() {
    let home = tempfile::tempdir().unwrap();
    configure_home(home.path(), &[("approval.policy", "plan")]);
    let server = Server::start_with(home.path(), &[], &[]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;

    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "需要批准的任务").await;
    assert_eq!(created.task.status, "draft", "{created:?}");
    let approval = created.approval.clone().expect("a plan approval");
    assert_eq!(approval.kind, "task_plan");
    assert_eq!(approval.status, "pending");
    assert_eq!(
        request(&mut ws, 3, TASKS_GET, json!({ "task_id": created.task.id }))
            .await
            .r
            .map(|value| serde_json::from_value::<TaskDetail>(value)
                .unwrap()
                .task
                .status),
        Some("draft".to_string())
    );

    let resolved = request(
        &mut ws,
        4,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": true }),
    )
    .await;
    assert!(resolved.ok, "{resolved:?}");
    let resolved: ApprovalResolveResult = serde_json::from_value(resolved.r.unwrap()).unwrap();
    assert_eq!(resolved.approval.status, "approved");
    assert_eq!(resolved.task.unwrap().status, "active");
    let subtask_id = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "awaiting_review").await;

    // 拒绝：任务取消，审批状态 rejected。
    let rejected = create_simple_task(&mut ws, 5, &bot.id, project.path(), "会被拒绝的任务").await;
    let approval = rejected.approval.clone().unwrap();
    let resolved = request(
        &mut ws,
        6,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": false, "reason": "不做" }),
    )
    .await;
    assert!(resolved.ok, "{resolved:?}");
    let resolved: ApprovalResolveResult = serde_json::from_value(resolved.r.unwrap()).unwrap();
    assert_eq!(resolved.approval.status, "rejected");
    assert_eq!(resolved.task.unwrap().status, "cancelled");
    let detail = request(
        &mut ws,
        7,
        TASKS_GET,
        json!({ "task_id": rejected.task.id }),
    )
    .await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert!(
        detail
            .subtasks
            .iter()
            .all(|subtask| subtask.status == "cancelled")
    );

    // 已经处理过的审批不能再次处理。
    let again = request(
        &mut ws,
        8,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": true }),
    )
    .await;
    assert_eq!(again.e.unwrap().code, "invalid_params");
    let audit = request(
        &mut ws,
        9,
        AUDIT_LIST,
        json!({ "action": "approvals.resolve", "limit": 10 }),
    )
    .await;
    let audit: AuditListResult = serde_json::from_value(audit.r.unwrap()).unwrap();
    assert!(
        audit
            .entries
            .iter()
            .any(|entry| entry.target.as_deref() == Some(approval.id.as_str()))
    );

    // 还没批准的 draft 任务可以直接取消，待处理审批也随之取消。
    let draft = create_simple_task(&mut ws, 10, &bot.id, project.path(), "取消草稿任务").await;
    let draft_approval = draft.approval.clone().unwrap();
    let cancelled = request(
        &mut ws,
        11,
        TASKS_CANCEL,
        json!({ "task_id": draft.task.id }),
    )
    .await;
    assert!(cancelled.ok, "{cancelled:?}");
    let cancelled: TaskDetail = serde_json::from_value(cancelled.r.unwrap()).unwrap();
    assert_eq!(cancelled.task.status, "cancelled");
    let listed = request(
        &mut ws,
        12,
        APPROVALS_LIST,
        json!({ "status": "pending", "task_id": draft.task.id }),
    )
    .await;
    let listed: ApprovalListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert!(listed.approvals.is_empty());
    let listed = request(
        &mut ws,
        13,
        APPROVALS_LIST,
        json!({ "task_id": draft.task.id }),
    )
    .await;
    let listed: ApprovalListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.approvals[0].id, draft_approval.id);
    assert_eq!(listed.approvals[0].status, "cancelled");

    // 改草稿任务的计划不能让任务绕过审批；会换一个新的计划审批。
    let draft = create_simple_task(&mut ws, 14, &bot.id, project.path(), "改计划的任务").await;
    let old_approval = draft.approval.clone().unwrap();
    let updated = request(
        &mut ws,
        15,
        TASKS_UPDATE_PLAN,
        json!({
            "task_id": draft.task.id,
            "subtasks": [{
                "title": "新步骤",
                "description": "新的说明",
                "acceptance": "新的验收",
                "bot_id": bot.id,
            }],
        }),
    )
    .await;
    assert!(updated.ok, "{updated:?}");
    let updated: TaskDetail = serde_json::from_value(updated.r.unwrap()).unwrap();
    assert_eq!(updated.task.status, "draft");
    let listed = request(
        &mut ws,
        16,
        APPROVALS_LIST,
        json!({ "status": "pending", "task_id": draft.task.id }),
    )
    .await;
    let listed: ApprovalListResult = serde_json::from_value(listed.r.unwrap()).unwrap();
    assert_eq!(listed.approvals.len(), 1);
    assert_ne!(listed.approvals[0].id, old_approval.id);
}

#[tokio::test]
async fn step_policy_requires_approval_before_the_first_dispatch() {
    let home = tempfile::tempdir().unwrap();
    configure_home(home.path(), &[("approval.policy", "step")]);
    let server = Server::start_with(home.path(), &[], &[]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "逐步批准").await;
    assert_eq!(created.task.status, "active");
    assert!(created.approval.is_none());
    let approval = wait_for_approval(&mut ws, &created.task.id, "subtask_step").await;
    let detail = request(&mut ws, 3, TASKS_GET, json!({ "task_id": created.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.subtasks[0].status, "awaiting_approval");

    let resolved = request(
        &mut ws,
        4,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": true }),
    )
    .await;
    assert!(resolved.ok, "{resolved:?}");
    let resolved: ApprovalResolveResult = serde_json::from_value(resolved.r.unwrap()).unwrap();
    assert_eq!(resolved.subtask.unwrap().status, "ready");
    let subtask_id = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "awaiting_review").await;

    // 拒绝一个子任务：子任务失败，任务不会被取消。
    let second = create_simple_task(&mut ws, 5, &bot.id, project.path(), "被拒绝的子任务").await;
    let approval = wait_for_approval(&mut ws, &second.task.id, "subtask_step").await;
    let resolved = request(
        &mut ws,
        6,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": false, "reason": "先不做" }),
    )
    .await;
    assert!(resolved.ok, "{resolved:?}");
    let detail = request(&mut ws, 7, TASKS_GET, json!({ "task_id": second.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.subtasks[0].status, "failed");
    assert_eq!(detail.task.status, "active");
}

#[tokio::test]
async fn dangerous_merge_waits_for_approval_then_performs_the_merge() {
    let home = tempfile::tempdir().unwrap();
    configure_home(
        home.path(),
        &[
            ("approval.policy", "auto"),
            ("approval.dangerous_actions", "merge"),
        ],
    );
    let server = Server::start_with(home.path(), &[], &[]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let project = tempfile::tempdir().unwrap();
    init_git_repo(project.path());
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "合并审批").await;
    let subtask_id = created.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "awaiting_review").await;
    let accepted = request(
        &mut ws,
        3,
        SUBTASKS_ACCEPT,
        json!({ "subtask_id": subtask_id }),
    )
    .await;
    assert!(accepted.ok, "{accepted:?}");
    let accepted: SubtaskResult = serde_json::from_value(accepted.r.unwrap()).unwrap();
    assert_eq!(accepted.task.unwrap().status, "awaiting_merge");

    let merge = request(
        &mut ws,
        4,
        TASKS_MERGE,
        json!({ "task_id": created.task.id, "action": "merge" }),
    )
    .await;
    assert!(merge.ok, "{merge:?}");
    let merge: TaskMergeResult = serde_json::from_value(merge.r.unwrap()).unwrap();
    assert!(!merge.merged);
    assert_eq!(merge.task.status, "awaiting_merge");
    let approval = merge.approval.expect("merge approval");
    assert_eq!(approval.kind, "merge");

    // 审批前没有合并。
    assert_eq!(
        git_ok(project.path(), &["rev-parse", "--abbrev-ref", "HEAD"]),
        "main"
    );
    let resolved = request(
        &mut ws,
        5,
        APPROVALS_RESOLVE,
        json!({ "approval_id": approval.id, "approved": true }),
    )
    .await;
    assert!(resolved.ok, "{resolved:?}");
    let resolved: ApprovalResolveResult = serde_json::from_value(resolved.r.unwrap()).unwrap();
    assert_eq!(resolved.task.unwrap().status, "done");
    let detail = request(&mut ws, 6, TASKS_GET, json!({ "task_id": created.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.task.status, "done");
    assert!(detail.task.merged_at.is_some());
}

#[tokio::test]
async fn file_secrets_are_injected_into_the_lead_and_worker_processes() {
    let home = tempfile::tempdir().unwrap();
    let server = Server::start_with(
        home.path(),
        &[],
        &[("SUJINN_STUB_ECHO_ENV", "DEEPSEEK_API_KEY")],
    );
    std::fs::create_dir_all(home.path().join("secrets")).unwrap();
    std::fs::write(home.path().join("secrets/DEEPSEEK_API_KEY"), "sk-secret").unwrap();
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;

    let sent = request(&mut ws, 1, CHAT_SEND, json!({ "text": "你好" })).await;
    assert!(sent.ok, "{sent:?}");
    let messages = wait_for_messages(&mut ws, 2, 2).await;
    assert!(
        messages[1]
            .content
            .contains("[env DEEPSEEK_API_KEY=sk-secret]"),
        "{}",
        messages[1].content
    );

    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 4, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 5, &bot.id, project.path(), "读取密钥").await;
    let subtask_id = created.subtasks[0].id.clone();
    let detail =
        wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "awaiting_review").await;
    let result = detail.subtasks[0].result.as_deref().unwrap_or("");
    assert!(
        result.contains("[env DEEPSEEK_API_KEY=sk-secret]"),
        "{result}"
    );
}

async fn wait_for_event(ws: &mut Ws, kind: &str, timeout: Duration) -> Event {
    tokio::time::timeout(timeout, async {
        loop {
            match next_frame(ws).await {
                Frame::Ev(event) if event.k == kind => return event,
                Frame::Ev(_) | Frame::Res(_) => continue,
                other => panic!("unexpected frame: {other:?}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {kind}"))
}

#[tokio::test]
async fn daily_budget_stops_dispatching_after_tokens_are_used() {
    let home = tempfile::tempdir().unwrap();
    configure_home(home.path(), &[("budget.daily_tokens", "1000")]);
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_TOKENS", "1000")]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let (mut event_ws, _) = connect_ws(&server, &server.auth_token).await;
    let _subscription = subscribe(&mut event_ws, 1, json!({ "since": 0 })).await;
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let first = create_simple_task(&mut ws, 2, &bot.id, project.path(), "先用掉预算").await;
    let subtask_id = first.subtasks[0].id.clone();
    wait_for_one_subtask(&mut ws, &first.task.id, &subtask_id, "awaiting_review").await;

    let event = wait_for_event(&mut event_ws, KIND_BUDGET_EXCEEDED, Duration::from_secs(10)).await;
    assert_eq!(event.d["scope"], "daily");
    assert_eq!(event.d["limit"], 1000);

    // 新任务不会派发。
    let second = create_simple_task(&mut ws, 3, &bot.id, project.path(), "超预算后的任务").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let detail = request(&mut ws, 4, TASKS_GET, json!({ "task_id": second.task.id })).await;
    let detail: TaskDetail = serde_json::from_value(detail.r.unwrap()).unwrap();
    assert_eq!(detail.subtasks[0].status, "pending");
}

#[tokio::test]
async fn stalled_worker_emits_a_warning() {
    let home = tempfile::tempdir().unwrap();
    configure_home(
        home.path(),
        &[
            ("limits.stall_warn_secs", "1"),
            ("limits.stall_kill_secs", "10"),
        ],
    );
    let server = Server::start_with(home.path(), &[], &[("SUJINN_STUB_DELAY_MS", "5000")]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let (mut event_ws, _) = connect_ws(&server, &server.auth_token).await;
    let _subscription = subscribe(&mut event_ws, 1, json!({ "since": 0 })).await;
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let _created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "慢任务").await;

    let event = wait_for_event(&mut event_ws, KIND_STALL_WARNING, Duration::from_secs(8)).await;
    assert_eq!(event.d["phase"], "warning");
    assert!(event.d["idle_secs"].as_u64().unwrap() >= 1);
}

#[tokio::test]
async fn auto_accept_marks_a_finished_subtask_done_without_lead_review() {
    let home = tempfile::tempdir().unwrap();
    configure_home(home.path(), &[("approval.auto_accept", "true")]);
    let server = Server::start_with(home.path(), &[], &[]);
    let (mut ws, _) = connect_ws(&server, &server.auth_token).await;
    let project = tempfile::tempdir().unwrap();
    let bot = create_stub_bot(&mut ws, 1, "实现者", "write").await;
    let created = create_simple_task(&mut ws, 2, &bot.id, project.path(), "自动验收").await;
    let subtask_id = created.subtasks[0].id.clone();
    let detail = wait_for_one_subtask(&mut ws, &created.task.id, &subtask_id, "done").await;
    assert_eq!(detail.task.status, "done");
    assert_eq!(detail.subtasks[0].status, "done");
}
