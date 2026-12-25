//! sujinn 的 RPC 客户端库：服务端发现、握手、请求、事件流。
//!
//! 命令行（`sujinn`）和 MCP 服务器（`sujinn-mcp`）共用这一份实现。
//! 它只依赖协议和存储层里的路径/令牌约定，不依赖服务端。

pub mod client;
pub mod config;

pub use client::{Client, ClientError, Inbound};
