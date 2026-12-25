//! 连接服务端的客户端：握手、请求、事件流、存活检测。
//!
//! 传输层（Unix socket 或 WebSocket）各自把文本帧送进一个通道，上层与传输无关。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use sujinn_proto::{
    CAP_CHAT, CAP_EVENTS_RESUME, ClientInfo, CompatVerdict, Event, Frame, Hello, HelloOk,
    MIN_COMPATIBLE_SERVER_VERSION, PROTOCOL_VERSION, Ping, Request, Response, Resync, compat,
};
use tokio::io::AsyncWriteExt;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;

use crate::config;

const INCOMING_BUFFER: usize = 256;
const OUTGOING_BUFFER: usize = 256;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// 多久发一次 ping。
const PING_INTERVAL: Duration = Duration::from_secs(20);
/// 多久没有收到任何帧就判定连接已死，主动断开。
const DEAD_AFTER: Duration = Duration::from_secs(45);
const MAX_FRAME_BYTES: usize = 1024 * 1024;

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Response>>>>;
type LastInbound = Arc<Mutex<Instant>>;

/// 一次请求为什么失败。
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// 连接、超时、协议解析等传输层问题。
    #[error(transparent)]
    Transport(#[from] anyhow::Error),
    /// 服务端返回的业务错误。
    #[error("{code}: {message}")]
    Rpc {
        code: String,
        message: String,
        data: Value,
    },
}

impl ClientError {
    pub fn code(&self) -> Option<&str> {
        match self {
            ClientError::Rpc { code, .. } => Some(code),
            ClientError::Transport(_) => None,
        }
    }

    pub fn data(&self) -> Option<&Value> {
        match self {
            ClientError::Rpc { data, .. } => Some(data),
            ClientError::Transport(_) => None,
        }
    }
}

/// 服务端推来的内容。
#[derive(Debug, Clone)]
pub enum Inbound {
    Event(Event),
    Resync(Resync),
}

enum Target {
    Unix(PathBuf),
    Ws(String),
}

/// 一条传输：入站文本、出站帧、断开信号、最后收到帧的时间。
struct Transport {
    incoming: mpsc::Receiver<String>,
    outgoing: mpsc::Sender<Frame>,
    dead: CancellationToken,
    last_inbound: LastInbound,
}

pub struct Client {
    outgoing: mpsc::Sender<Frame>,
    pending: Pending,
    inbound: mpsc::Receiver<Inbound>,
    next_id: u64,
    hello_ok: HelloOk,
}

impl Client {
    /// 连接服务端并完成握手。
    ///
    /// 地址和令牌的取法：命令行参数 → 环境变量 `SUJINN_SERVER` / `SUJINN_TOKEN` →
    /// 配置文件里的默认服务端 → 本机运行中的 `sujinnd`（读 `run/sujinnd.json`）。
    pub async fn connect(server: Option<&str>, token: Option<&str>) -> Result<Self, ClientError> {
        let (target, token) = resolve(server, token).map_err(ClientError::Transport)?;
        let transport = match target {
            Target::Unix(path) => unix_io(&path).await?,
            Target::Ws(url) => ws_io(&url).await?,
        };
        Self::handshake(transport, token).await
    }

    async fn handshake(transport: Transport, token: String) -> Result<Self, ClientError> {
        let Transport {
            mut incoming,
            outgoing,
            dead,
            last_inbound,
        } = transport;

        let hello = Frame::Hello(Hello {
            protocol: PROTOCOL_VERSION,
            min_server: MIN_COMPATIBLE_SERVER_VERSION,
            client: ClientInfo {
                name: "sujinn".into(),
                version: env!("CARGO_PKG_VERSION").into(),
            },
            capabilities: vec![CAP_CHAT.into(), CAP_EVENTS_RESUME.into()],
            token: Some(token),
        });
        outgoing
            .send(hello)
            .await
            .map_err(|_| ClientError::Transport(anyhow!("connection closed before hello")))?;

        let first = tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming.recv())
            .await
            .map_err(|_| ClientError::Transport(anyhow!("handshake timed out")))?
            .ok_or_else(|| ClientError::Transport(anyhow!("connection closed during handshake")))?;
        let hello_ok = match serde_json::from_str::<Frame>(&first)
            .map_err(|error| ClientError::Transport(error.into()))?
        {
            Frame::HelloOk(hello_ok) => hello_ok,
            Frame::Res(response) => return Err(rpc_error(&response)),
            other => {
                return Err(ClientError::Transport(anyhow!(
                    "unexpected first frame: {other:?}"
                )));
            }
        };
        match compat::evaluate_compat(
            PROTOCOL_VERSION,
            MIN_COMPATIBLE_SERVER_VERSION,
            Some(hello_ok.protocol),
            Some(hello_ok.min_client),
        ) {
            CompatVerdict::Ok { .. } => {}
            CompatVerdict::Blocked { reason, .. } => {
                return Err(ClientError::Transport(anyhow!(
                    "incompatible server: {reason:?}"
                )));
            }
        }

        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let (inbound_tx, inbound) = mpsc::channel(OUTGOING_BUFFER);
        tokio::spawn(reader_loop(
            incoming,
            pending.clone(),
            inbound_tx,
            last_inbound.clone(),
        ));

        // 存活检测：定期 ping；太久没有收到任何帧就主动断开，让等待中的请求失败而不是挂住。
        let ping_outgoing = outgoing.clone();
        let ping_dead = dead.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(PING_INTERVAL);
            ticker.tick().await;
            loop {
                tokio::select! {
                    _ = ping_dead.cancelled() => return,
                    _ = ticker.tick() => {
                        let stale = last_inbound
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .elapsed() > DEAD_AFTER;
                        if stale || ping_outgoing.send(Frame::Ping(Ping { ts: 0 })).await.is_err() {
                            ping_dead.cancel();
                            return;
                        }
                    }
                }
            }
        });

        Ok(Self {
            outgoing,
            pending,
            inbound,
            next_id: 1,
            hello_ok,
        })
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Result<Value, ClientError> {
        self.request_with(method, params, None).await
    }

    /// 发一个请求并等响应。`idem` 是幂等键，重复提交返回第一次的结果。
    pub async fn request_with(
        &mut self,
        method: &str,
        params: Value,
        idem: Option<String>,
    ) -> Result<Value, ClientError> {
        let id = self.next_id;
        self.next_id += 1;
        let (tx, rx) = oneshot::channel();
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id, tx);
        let sent = self
            .outgoing
            .send(Frame::Req(Request {
                id,
                m: method.to_string(),
                p: params,
                idem,
            }))
            .await;
        if sent.is_err() {
            self.take_pending(id);
            return Err(ClientError::Transport(anyhow!("connection closed")));
        }
        match tokio::time::timeout(REQUEST_TIMEOUT, rx).await {
            Ok(Ok(response)) => {
                if response.ok {
                    Ok(response.r.unwrap_or(Value::Null))
                } else {
                    Err(rpc_error(&response))
                }
            }
            Ok(Err(_)) => Err(ClientError::Transport(anyhow!(
                "connection closed before the response"
            ))),
            Err(_) => {
                self.take_pending(id);
                Err(ClientError::Transport(anyhow!("request timed out")))
            }
        }
    }

    fn take_pending(&self, id: u64) {
        self.pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&id);
    }

    /// 下一条服务端事件或重同步通知。连接断开后返回 `None`。
    pub async fn next(&mut self) -> Option<Inbound> {
        self.inbound.recv().await
    }

    pub fn hello_ok(&self) -> &HelloOk {
        &self.hello_ok
    }
}

fn rpc_error(response: &Response) -> ClientError {
    match &response.e {
        Some(error) => ClientError::Rpc {
            code: error.code.clone(),
            message: error.message.clone(),
            data: error.data.clone().unwrap_or(Value::Null),
        },
        None => ClientError::Rpc {
            code: "unknown".into(),
            message: "the server reported a failure without details".into(),
            data: Value::Null,
        },
    }
}

async fn reader_loop(
    mut incoming: mpsc::Receiver<String>,
    pending: Pending,
    inbound: mpsc::Sender<Inbound>,
    last_inbound: LastInbound,
) {
    while let Some(text) = incoming.recv().await {
        *last_inbound.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        let Ok(frame) = serde_json::from_str::<Frame>(&text) else {
            continue;
        };
        match frame {
            Frame::Res(response) => {
                let waiter = pending
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&response.id);
                if let Some(waiter) = waiter {
                    let _ = waiter.send(response);
                }
            }
            Frame::Ev(event) => {
                if inbound.send(Inbound::Event(event)).await.is_err() {
                    return;
                }
            }
            Frame::Resync(resync) => {
                if inbound.send(Inbound::Resync(resync)).await.is_err() {
                    return;
                }
            }
            _ => {}
        }
    }
    // 连接断开：让所有等待中的请求立即失败。
    pending.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// 决定连哪个服务端、用什么令牌。
fn resolve(server: Option<&str>, token: Option<&str>) -> Result<(Target, String)> {
    let server = server
        .map(str::to_string)
        .or_else(|| std::env::var("SUJINN_SERVER").ok());
    let mut token = token
        .map(str::to_string)
        .or_else(|| std::env::var("SUJINN_TOKEN").ok());

    if let Some(server) = server {
        let target = parse_target(&server)?;
        if token.is_none() {
            token = config::token_for(&server);
        }
        // 显式给了本机 socket 路径时，从它旁边的运行时元数据里取令牌。
        if token.is_none()
            && let Target::Unix(path) = &target
        {
            token = runtime_token(path);
        }
        let token = token.ok_or_else(|| {
            anyhow!("no token for {server}; run `sujinn pair <link>` or pass --token")
        })?;
        return Ok((target, token));
    }

    if let Some((server, saved)) = config::default_server() {
        let token = token
            .or(saved)
            .ok_or_else(|| anyhow!("no token for {server}; run `sujinn pair <link>`"))?;
        return Ok((parse_target(&server)?, token));
    }

    // 本机运行中的服务端：socket 路径和运行时令牌都在数据目录里。
    let paths = sujinn_core::Paths::resolve(None)?;
    if paths.socket.exists() {
        let metadata = std::fs::read_to_string(paths.run_dir.join("sujinnd.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<RuntimeMetadata>(&raw).ok());
        let token = match (token, metadata) {
            (Some(token), _) => token,
            (None, Some(metadata)) => metadata.auth_token,
            (None, None) => bail!(
                "no token for {}; is sujinnd up to date?",
                paths.socket.display()
            ),
        };
        return Ok((Target::Unix(paths.socket), token));
    }

    bail!(
        "no running sujinnd at {}; pass --server or run `sujinn pair <link>`",
        paths.socket.display()
    )
}

#[derive(Debug, Deserialize)]
struct RuntimeMetadata {
    auth_token: String,
}

/// socket 旁边的 `sujinnd.json` 里的运行时令牌。
fn runtime_token(socket: &std::path::Path) -> Option<String> {
    let raw = std::fs::read_to_string(socket.parent()?.join("sujinnd.json")).ok()?;
    serde_json::from_str::<RuntimeMetadata>(&raw)
        .ok()
        .map(|metadata| metadata.auth_token)
}

fn parse_target(server: &str) -> Result<Target> {
    if let Some(path) = server.strip_prefix("unix://") {
        return Ok(Target::Unix(PathBuf::from(path)));
    }
    if server.starts_with("ws://") || server.starts_with("wss://") {
        return Ok(Target::Ws(server.to_string()));
    }
    bail!("server must be unix:///path or ws://host:port/rpc");
}

async fn unix_io(path: &PathBuf) -> Result<Transport, ClientError> {
    let stream = tokio::time::timeout(CONNECT_TIMEOUT, UnixStream::connect(path))
        .await
        .map_err(|_| ClientError::Transport(anyhow!("connecting to {} timed out", path.display())))?
        .with_context(|| format!("cannot connect to {}", path.display()))?;
    let (reader, mut writer) = stream.into_split();
    let (in_tx, incoming) = mpsc::channel::<String>(INCOMING_BUFFER);
    let (outgoing, mut out_rx) = mpsc::channel::<Frame>(OUTGOING_BUFFER);
    let dead = CancellationToken::new();
    let last_inbound: LastInbound = Arc::new(Mutex::new(Instant::now()));

    let reader_last = last_inbound.clone();
    tokio::spawn(async move {
        let mut lines = FramedRead::new(reader, LinesCodec::new_with_max_length(MAX_FRAME_BYTES));
        while let Some(line) = lines.next().await {
            *reader_last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
            match line {
                Ok(line) if !line.trim().is_empty() => {
                    if in_tx.send(line).await.is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(_) => break,
            }
        }
    });
    let writer_dead = dead.clone();
    tokio::spawn(async move {
        loop {
            let frame = tokio::select! {
                _ = writer_dead.cancelled() => break,
                frame = out_rx.recv() => match frame { Some(frame) => frame, None => break },
            };
            let Ok(mut text) = serde_json::to_string(&frame) else {
                continue;
            };
            text.push('\n');
            if writer.write_all(text.as_bytes()).await.is_err() {
                break;
            }
        }
    });

    Ok(Transport {
        incoming,
        outgoing,
        dead,
        last_inbound,
    })
}

async fn ws_io(url: &str) -> Result<Transport, ClientError> {
    let (stream, _) = tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url))
        .await
        .map_err(|_| ClientError::Transport(anyhow!("connecting to {url} timed out")))?
        .with_context(|| format!("cannot connect to {url}"))?;
    let (mut sink, mut stream) = stream.split();
    let (in_tx, incoming) = mpsc::channel::<String>(INCOMING_BUFFER);
    let (outgoing, mut out_rx) = mpsc::channel::<Frame>(OUTGOING_BUFFER);
    let dead = CancellationToken::new();
    let last_inbound: LastInbound = Arc::new(Mutex::new(Instant::now()));

    let reader_last = last_inbound.clone();
    tokio::spawn(async move {
        while let Some(Ok(message)) = stream.next().await {
            *reader_last.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
            match message {
                WsMessage::Text(text) => {
                    if in_tx.send(text.to_string()).await.is_err() {
                        break;
                    }
                }
                WsMessage::Close(_) => break,
                _ => {}
            }
        }
    });
    let writer_dead = dead.clone();
    tokio::spawn(async move {
        loop {
            let frame = tokio::select! {
                _ = writer_dead.cancelled() => break,
                frame = out_rx.recv() => match frame { Some(frame) => frame, None => break },
            };
            let Ok(text) = serde_json::to_string(&frame) else {
                continue;
            };
            if sink.send(WsMessage::Text(text.into())).await.is_err() {
                break;
            }
        }
    });

    Ok(Transport {
        incoming,
        outgoing,
        dead,
        last_inbound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_parsing() {
        assert!(
            matches!(parse_target("unix:///tmp/x.sock"), Ok(Target::Unix(p)) if p == std::path::Path::new("/tmp/x.sock"))
        );
        assert!(matches!(
            parse_target("ws://127.0.0.1:8787/rpc"),
            Ok(Target::Ws(_))
        ));
        assert!(matches!(
            parse_target("wss://example.com/rpc"),
            Ok(Target::Ws(_))
        ));
        assert!(parse_target("http://example.com").is_err());
    }

    #[test]
    fn rpc_errors_carry_code_and_data() {
        let response = Response::err(
            1,
            sujinn_proto::RpcError::new("resync_required", "gap")
                .with_data(serde_json::json!({ "last_event_id": 9 })),
        );
        let error = rpc_error(&response);
        assert_eq!(error.code(), Some("resync_required"));
        assert_eq!(error.data().unwrap()["last_event_id"], 9);
        assert!(error.to_string().starts_with("resync_required:"));
    }
}
