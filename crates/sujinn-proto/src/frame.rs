//! 协议帧。JSON 上用 `t` 字段区分类型；Unix socket 上每行一帧。
//!
//! 未知字段一律忽略，客户端和服务端因此可以在不同版本之间漂移。

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 一帧协议消息。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t")]
pub enum Frame {
    /// 客户端请求。
    #[serde(rename = "req")]
    Req(Request),
    /// 服务端响应，`id` 与请求对应。
    #[serde(rename = "res")]
    Res(Response),
    /// 服务端事件，`id` 是事件日志里的自增序号。
    #[serde(rename = "ev")]
    Ev(Event),
    /// 连接的第一帧：客户端说明自己的协议版本和能力。
    #[serde(rename = "hello")]
    Hello(Hello),
    /// 握手成功。
    #[serde(rename = "hello.ok")]
    HelloOk(HelloOk),
    #[serde(rename = "ping")]
    Ping(Ping),
    #[serde(rename = "pong")]
    Pong(Pong),
    /// 订阅跟不上或事件缺口太大，客户端应带上 `from` 重新订阅。
    #[serde(rename = "resync")]
    Resync(Resync),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    /// 客户端生成的请求号，响应原样带回。
    pub id: u64,
    /// 方法名，例如 `status.get`。
    pub m: String,
    /// 方法参数。
    #[serde(default)]
    pub p: Value,
    /// 幂等键。有副作用的请求带它，服务端缓存结果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idem: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub e: Option<RpcError>,
}

impl Response {
    pub fn ok(id: u64, result: impl Into<Value>) -> Self {
        Self {
            id,
            ok: true,
            r: Some(result.into()),
            e: None,
        }
    }

    pub fn err(id: u64, error: RpcError) -> Self {
        Self {
            id,
            ok: false,
            r: None,
            e: Some(error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RpcError {
    /// 稳定的错误码：`invalid_params`、`method_not_found`、`unauthorized`、`internal` 等。
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

impl RpcError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            data: None,
        }
    }

    pub fn with_data(mut self, data: impl Into<Value>) -> Self {
        self.data = Some(data.into());
        self
    }
}

/// 一条事件。事件先写进服务端的日志，再推给订阅者。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// 事件日志里的自增序号，客户端用它做断线补发的游标。
    pub id: i64,
    /// 毫秒时间戳。
    pub ts: i64,
    /// 事件种类，例如 `chat.user_message`。
    pub k: String,
    #[serde(default)]
    pub d: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtask_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// 客户端实现的协议版本。缺失按 0 处理，于是老客户端会得到明确的升级提示。
    #[serde(default)]
    pub protocol: u32,
    /// 客户端能接受的最低服务端协议版本。缺失按 0 处理。
    #[serde(default)]
    pub min_server: u32,
    pub client: ClientInfo,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// 设备令牌。M0 的 loopback 连接不需要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HelloOk {
    /// 服务端实现的协议版本。缺失按 0 处理。
    #[serde(default)]
    pub protocol: u32,
    /// 服务端能接受的最低客户端协议版本。缺失按 0 处理。
    #[serde(default)]
    pub min_client: u32,
    pub server: ServerInfo,
    #[serde(default)]
    pub capabilities: Vec<String>,
    /// 这条连接的身份：`local`、`device` 或 `ticket`。
    #[serde(default)]
    pub principal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceInfo>,
    /// 握手时事件日志的最后一条序号。
    pub last_event_id: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ping {
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pong {
    pub ts: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Resync {
    pub reason: String,
    /// 客户端已经收到的最后一条事件序号。
    pub from: i64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compat::CAP_CHAT;

    #[test]
    fn request_serializes_with_tag_and_optional_idem() {
        let req = Request {
            id: 7,
            m: "chat.send".into(),
            p: serde_json::json!({ "text": "你好" }),
            idem: None,
        };
        let s = serde_json::to_string(&Frame::Req(req)).unwrap();
        assert_eq!(
            s,
            r#"{"t":"req","id":7,"m":"chat.send","p":{"text":"你好"}}"#
        );
    }

    #[test]
    fn frame_roundtrips() {
        let frames = vec![
            Frame::Hello(Hello {
                protocol: 1,
                min_server: 1,
                client: ClientInfo {
                    name: "sujinn".into(),
                    version: "0.1.0".into(),
                },
                capabilities: vec![CAP_CHAT.into()],
                token: None,
            }),
            Frame::Res(Response::ok(3, serde_json::json!({ "ok": true }))),
            Frame::Res(Response::err(
                4,
                RpcError::new("invalid_params", "bad")
                    .with_data(serde_json::json!({ "field": "text" })),
            )),
            Frame::Ev(Event {
                id: 12,
                ts: 1_766_650_000_000,
                k: "chat.user_message".into(),
                d: serde_json::json!({ "text": "hi" }),
                task_id: None,
                subtask_id: None,
            }),
            Frame::Ping(Ping { ts: 1 }),
            Frame::Pong(Pong { ts: 1 }),
            Frame::Resync(Resync {
                reason: "lagged".into(),
                from: 9,
            }),
        ];
        for frame in frames {
            let s = serde_json::to_string(&frame).unwrap();
            let back: Frame = serde_json::from_str(&s).unwrap();
            assert_eq!(frame, back, "roundtrip failed for {s}");
        }
    }

    #[test]
    fn hello_ok_uses_dotted_tag() {
        let s = serde_json::to_string(&Frame::HelloOk(HelloOk {
            protocol: 1,
            min_client: 1,
            server: ServerInfo {
                name: "sujinnd".into(),
                version: "0.1.0".into(),
            },
            capabilities: vec![],
            principal: "local".into(),
            device: None,
            last_event_id: 0,
        }))
        .unwrap();
        assert!(s.starts_with(r#"{"t":"hello.ok","#), "{s}");
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let frame: Frame =
            serde_json::from_str(r#"{"t":"req","id":1,"m":"status.get","p":{},"future":true}"#)
                .unwrap();
        match frame {
            Frame::Req(req) => {
                assert_eq!(req.id, 1);
                assert_eq!(req.m, "status.get");
                assert_eq!(req.p, serde_json::json!({}));
                assert_eq!(req.idem, None);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[test]
    fn request_without_params_defaults_to_null() {
        let frame: Frame = serde_json::from_str(r#"{"t":"req","id":2,"m":"status.get"}"#).unwrap();
        match frame {
            Frame::Req(req) => assert_eq!(req.p, Value::Null),
            other => panic!("unexpected frame: {other:?}"),
        }
    }

    #[test]
    fn hello_without_versions_is_protocol_zero() {
        let frame: Frame =
            serde_json::from_str(r#"{"t":"hello","client":{"name":"old","version":"0"}}"#).unwrap();
        match frame {
            Frame::Hello(hello) => {
                assert_eq!(hello.protocol, 0);
                assert_eq!(hello.min_server, 0);
            }
            other => panic!("unexpected frame: {other:?}"),
        }
    }
}
