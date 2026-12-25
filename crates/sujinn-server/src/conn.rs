//! 连接处理：握手、请求循环、订阅。
//!
//! 传输层（Unix socket 或 WebSocket）各自把文本帧送进一个通道，连接循环与传输无关。
//! 发送分两条队列：控制面（响应、重同步）和数据面（事件）。慢客户端只会堵住自己的事件队列，
//! 请求循环和退订仍然能处理。

use std::sync::Arc;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use axum::extract::ws::{CloseFrame, Message, WebSocket};
use futures_util::{SinkExt, StreamExt};
use sujinn_proto::{
    CompatVerdict, DeviceInfo, Frame, HelloOk, MIN_COMPATIBLE_CLIENT_VERSION, PROTOCOL_VERSION,
    Response, RpcError, ServerInfo, compat,
};
use tokio::io::AsyncWriteExt;
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;
use tokio_util::codec::{FramedRead, LinesCodec};
use tokio_util::sync::CancellationToken;

use crate::rpc::{self, ConnCtx};
use crate::state::AppState;

const INCOMING_BUFFER: usize = 256;
const CONTROL_BUFFER: usize = 256;
const DATA_BUFFER: usize = 1024;
/// 单帧上限：1 MiB。
pub const MAX_FRAME_BYTES: usize = 1024 * 1024;
/// 握手限时。
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// WebSocket 关闭码。4001 到 4003 是应用层的拒绝原因。
const CLOSE_NORMAL: u16 = 1000;
const CLOSE_UNAUTHORIZED: u16 = 4001;
const CLOSE_INCOMPATIBLE: u16 = 4002;
const CLOSE_PROTOCOL_ERROR: u16 = 4003;

/// 一条连接如何结束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// 客户端关闭或网络断开。
    Closed,
    Unauthorized,
    Incompatible,
    ProtocolError,
}

impl Outcome {
    fn close_code(self) -> u16 {
        match self {
            Outcome::Closed => CLOSE_NORMAL,
            Outcome::Unauthorized => CLOSE_UNAUTHORIZED,
            Outcome::Incompatible => CLOSE_INCOMPATIBLE,
            Outcome::ProtocolError => CLOSE_PROTOCOL_ERROR,
        }
    }
}

/// 连接槽：连接结束时归还名额。
struct ConnectionSlot {
    state: Arc<AppState>,
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.state.release_connection();
    }
}

pub struct Channels {
    pub control: mpsc::Sender<Frame>,
    pub data: mpsc::Sender<Frame>,
}

/// 接受本机 Unix socket 上的连接。
pub async fn accept_unix(state: Arc<AppState>, listener: UnixListener, stop: CancellationToken) {
    loop {
        tokio::select! {
            _ = stop.cancelled() => return,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    if !state.try_acquire_connection() {
                        tracing::warn!("connection limit reached; dropping a unix connection");
                        continue;
                    }
                    let slot = ConnectionSlot { state: state.clone() };
                    let state = state.clone();
                    tokio::spawn(async move {
                        let (incoming, channels) = unix_io(stream);
                        run_connection(state, incoming, channels, None, Arc::new(AtomicU16::new(CLOSE_NORMAL))).await;
                        drop(slot);
                    });
                }
                Err(error) => {
                    tracing::warn!("unix accept failed: {error}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            },
        }
    }
}

/// 处理一条已升级的 WebSocket 连接。调用方已检查源地址、Host 和 Origin。
pub async fn handle_ws(state: Arc<AppState>, socket: WebSocket, endpoint: Option<String>) {
    let (mut sink, mut stream) = socket.split();
    let (in_tx, incoming) = mpsc::channel::<String>(INCOMING_BUFFER);
    let (control_tx, mut control_rx) = mpsc::channel::<Frame>(CONTROL_BUFFER);
    let (data_tx, mut data_rx) = mpsc::channel::<Frame>(DATA_BUFFER);
    let close_code = Arc::new(AtomicU16::new(CLOSE_NORMAL));

    tokio::spawn(async move {
        while let Some(Ok(message)) = stream.next().await {
            match message {
                Message::Text(text) => {
                    if in_tx.send(text.to_string()).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });
    let writer_code = close_code.clone();
    let writer = tokio::spawn(async move {
        let mut data_open = true;
        loop {
            let frame = tokio::select! {
                biased;
                frame = control_rx.recv() => match frame {
                    Some(frame) => frame,
                    // 控制面关闭说明连接循环已结束：把队列里的响应发完就收尾。
                    None => break,
                },
                frame = data_rx.recv(), if data_open => match frame {
                    Some(frame) => frame,
                    None => { data_open = false; continue }
                },
            };
            let Ok(text) = serde_json::to_string(&frame) else {
                continue;
            };
            if sink.send(Message::Text(text.into())).await.is_err() {
                break;
            }
        }
        let code = writer_code.load(Ordering::SeqCst);
        if code != CLOSE_NORMAL {
            let reason = match code {
                CLOSE_UNAUTHORIZED => "Unauthorized",
                CLOSE_INCOMPATIBLE => "Incompatible protocol",
                _ => "Protocol error",
            };
            let _ = sink
                .send(Message::Close(Some(CloseFrame {
                    code,
                    reason: reason.into(),
                })))
                .await;
        }
    });

    let channels = Channels {
        control: control_tx,
        data: data_tx,
    };
    run_connection(state, incoming, channels, endpoint, close_code).await;
    let _ = writer.await;
}

fn unix_io(stream: UnixStream) -> (mpsc::Receiver<String>, Channels) {
    let (in_tx, in_rx) = mpsc::channel::<String>(INCOMING_BUFFER);
    let (control_tx, mut control_rx) = mpsc::channel::<Frame>(CONTROL_BUFFER);
    let (data_tx, mut data_rx) = mpsc::channel::<Frame>(DATA_BUFFER);
    let (reader, mut writer) = stream.into_split();

    tokio::spawn(async move {
        let mut lines = FramedRead::new(reader, LinesCodec::new_with_max_length(MAX_FRAME_BYTES));
        while let Some(line) = lines.next().await {
            match line {
                Ok(line) if !line.trim().is_empty() => {
                    if in_tx.send(line).await.is_err() {
                        break;
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!("unix frame rejected: {error}");
                    break;
                }
            }
        }
    });
    tokio::spawn(async move {
        let mut data_open = true;
        loop {
            let frame = tokio::select! {
                biased;
                frame = control_rx.recv() => match frame {
                    Some(frame) => frame,
                    None => break,
                },
                frame = data_rx.recv(), if data_open => match frame {
                    Some(frame) => frame,
                    None => { data_open = false; continue }
                },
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

    (
        in_rx,
        Channels {
            control: control_tx,
            data: data_tx,
        },
    )
}

async fn run_connection(
    state: Arc<AppState>,
    mut incoming: mpsc::Receiver<String>,
    channels: Channels,
    endpoint: Option<String>,
    close_code: Arc<AtomicU16>,
) -> Outcome {
    let Channels {
        control: outgoing,
        data,
    } = channels;

    // 第一帧必须是 hello，而且要在限时内到达。
    let first = match tokio::time::timeout(HANDSHAKE_TIMEOUT, incoming.recv()).await {
        Ok(Some(text)) => text,
        Ok(None) => return Outcome::Closed,
        Err(_) => {
            return refuse(
                &outgoing,
                &close_code,
                Outcome::ProtocolError,
                RpcError::new("protocol_error", "handshake timed out"),
            )
            .await;
        }
    };
    let hello = match serde_json::from_str::<Frame>(&first) {
        Ok(Frame::Hello(hello)) => hello,
        _ => {
            return refuse(
                &outgoing,
                &close_code,
                Outcome::ProtocolError,
                RpcError::new("protocol_error", "the first frame must be hello"),
            )
            .await;
        }
    };

    // 令牌：运行时令牌（本机）、设备令牌或配对票据。
    let Some(principal) = state.auth.authenticate(hello.token.as_deref()) else {
        return refuse(
            &outgoing,
            &close_code,
            Outcome::Unauthorized,
            RpcError::new("unauthorized", "missing or invalid token"),
        )
        .await;
    };

    match compat::evaluate_compat(
        hello.protocol,
        // 客户端能接受的最低服务端版本来自 hello；服务端自己的版本和它对客户端的要求是常量。
        hello.min_server,
        Some(PROTOCOL_VERSION),
        Some(MIN_COMPATIBLE_CLIENT_VERSION),
    ) {
        CompatVerdict::Ok { .. } => {}
        CompatVerdict::Blocked {
            reason,
            client_protocol_version,
            server_protocol_version,
            required_client_protocol_version,
            required_server_protocol_version,
        } => {
            let (code, message) = match reason {
                sujinn_proto::BlockReason::ClientTooOld => (
                    "client_too_old",
                    format!(
                        "this client speaks protocol {client_protocol_version}; the server requires at least {required_client_protocol_version}"
                    ),
                ),
                sujinn_proto::BlockReason::ServerTooOld => (
                    "server_too_old",
                    format!(
                        "this server speaks protocol {server_protocol_version}; the client requires at least {required_server_protocol_version}"
                    ),
                ),
            };
            return refuse(
                &outgoing,
                &close_code,
                Outcome::Incompatible,
                RpcError::new(code, message),
            )
            .await;
        }
    }

    let device = principal.device_id().and_then(|id| {
        state
            .auth
            .store()
            .device(id)
            .ok()
            .flatten()
            .map(|device| DeviceInfo {
                id: device.id,
                label: device.label,
            })
    });
    let hello_ok = HelloOk {
        protocol: PROTOCOL_VERSION,
        min_client: MIN_COMPATIBLE_CLIENT_VERSION,
        server: ServerInfo {
            name: "sujinnd".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        },
        capabilities: sujinn_proto::compat::SERVER_CAPABILITIES
            .iter()
            .map(|cap| cap.to_string())
            .collect(),
        principal: principal.kind().to_string(),
        device,
        last_event_id: state.events.last_id().unwrap_or(0),
    };
    if outgoing.send(Frame::HelloOk(hello_ok)).await.is_err() {
        return Outcome::Closed;
    }

    let mut ctx = ConnCtx {
        outgoing: outgoing.clone(),
        data,
        stop: CancellationToken::new(),
        subs: Default::default(),
        principal: principal.clone(),
        endpoint,
    };
    let stop = ctx.stop.clone();
    let connection_id = principal
        .device_id()
        .map(|device_id| state.register_connection(device_id, ctx.stop.clone()));

    let outcome = loop {
        tokio::select! {
            _ = stop.cancelled() => {
                let _ = outgoing.send(Frame::Res(Response::err(0, RpcError::new("unauthorized", "device revoked")))).await;
                break Outcome::Unauthorized;
            }
            message = incoming.recv() => {
                let Some(text) = message else { break Outcome::Closed };
                let frame: Frame = match serde_json::from_str(&text) {
                    Ok(frame) => frame,
                    Err(error) => {
                        let _ = outgoing
                            .send(Frame::Res(Response::err(
                                0,
                                RpcError::new("protocol_error", format!("invalid frame: {error}")),
                            )))
                            .await;
                        continue;
                    }
                };
                match frame {
                    Frame::Req(request) => {
                        let result = rpc::dispatch(&state, &mut ctx, &request.m, request.p, request.idem).await;
                        let response = match result {
                            Ok(value) => Response::ok(request.id, value),
                            Err(error) => Response::err(request.id, error),
                        };
                        if outgoing.send(Frame::Res(response)).await.is_err() {
                            break Outcome::Closed;
                        }
                    }
                    Frame::Ping(ping) => {
                        if outgoing.send(Frame::Pong(sujinn_proto::Pong { ts: ping.ts })).await.is_err() {
                            break Outcome::Closed;
                        }
                    }
                    Frame::Hello(_) => {
                        let _ = outgoing
                            .send(Frame::Res(Response::err(
                                0,
                                RpcError::new("protocol_error", "hello was already sent"),
                            )))
                            .await;
                    }
                    _ => {}
                }
            }
        }
    };

    if let (Some(device_id), Some(connection_id)) = (principal.device_id(), connection_id) {
        state.unregister_connection(device_id, connection_id);
    }
    close_code.store(outcome.close_code(), Ordering::SeqCst);
    outcome
}

async fn refuse(
    outgoing: &mpsc::Sender<Frame>,
    close_code: &AtomicU16,
    outcome: Outcome,
    error: RpcError,
) -> Outcome {
    close_code.store(outcome.close_code(), Ordering::SeqCst);
    let _ = outgoing.send(Frame::Res(Response::err(0, error))).await;
    outcome
}
