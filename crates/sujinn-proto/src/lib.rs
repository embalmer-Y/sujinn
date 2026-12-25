//! sujinn 客户端与服务端之间的协议定义：帧、握手、方法参数、事件。
//!
//! 服务端（`sujinnd`）、命令行（`sujinn`）和 `sujinn-mcp` 共用这一份定义；
//! Web 客户端的类型由 `ts-rs` 从这里生成。
//!
//! 演进规则（照 Orca 的做法）：只做加法变更。可选字段、新方法、可忽略事件不算破坏性变更；
//! 删除方法、增加必填参数、改变字段语义、帧格式或认证方式才升协议版本。

pub mod compat;
pub mod frame;
pub mod methods;
pub mod pairing;

pub use compat::{
    BlockReason, CAP_CHAT, CAP_EVENTS_RESUME, CAP_PAIRING, CAP_PAIRING_TICKET_EXCHANGE,
    CompatVerdict, MIN_COMPATIBLE_CLIENT_VERSION, MIN_COMPATIBLE_SERVER_VERSION, PROTOCOL_VERSION,
};
pub use frame::{
    ClientInfo, DeviceInfo, Event, Frame, Hello, HelloOk, Ping, Pong, Request, Response, Resync,
    RpcError, ServerInfo,
};
pub use methods::*;
