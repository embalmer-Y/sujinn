//! HTTP 表面：健康检查和 WebSocket 升级。
//!
//! Web 客户端的静态资源在 M1 的最后一步加入。

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use axum::extract::{ConnectInfo, State, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::json;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tower_http::services::{ServeDir, ServeFile};

use crate::conn;
use crate::state::AppState;

pub async fn serve(
    state: Arc<AppState>,
    listener: TcpListener,
    stop: CancellationToken,
    web_dist: Option<PathBuf>,
) -> anyhow::Result<()> {
    let mut app = Router::new()
        .route("/api/health", get(health))
        .route("/api/live", get(live))
        .route("/api/ready", get(ready))
        .route("/rpc", get(ws_handler))
        .with_state(state);
    // 浏览器聊天页：静态资源，找不到的路径回退到 index.html（单页应用）。
    if let Some(dir) = web_dist.filter(|dir| dir.is_dir()) {
        let index = dir.join("index.html");
        app = app.fallback_service(ServeDir::new(dir).not_found_service(ServeFile::new(index)));
    }
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { stop.cancelled().await })
    .await?;
    Ok(())
}

async fn health(State(state): State<Arc<AppState>>) -> Json<serde_json::Value> {
    Json(json!({
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
        "protocol": sujinn_proto::PROTOCOL_VERSION,
        "uptime_secs": state.started.elapsed().as_secs(),
    }))
}

async fn live() -> &'static str {
    "ok"
}

async fn ready(State(state): State<Arc<AppState>>) -> Response {
    let ok = state
        .db
        .with(|conn| Ok(conn.query_row("SELECT 1", [], |row| row.get::<_, i64>(0))?))
        .is_ok();
    if ok {
        (StatusCode::OK, "ready").into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, "not ready").into_response()
    }
}

/// WebSocket 升级前的三道检查：源地址、Host、Origin。
///
/// 没有它们，本机监听的 WebSocket 会被任何网页跨站连接（CSWSH），DNS 重绑定也能绕过 loopback 限制。
async fn ws_handler(
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AppState>>,
) -> Response {
    if !state.source_allowed(peer.ip()) {
        return (StatusCode::FORBIDDEN, "source address not allowed").into_response();
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !state.host_allowed(host) {
        return (StatusCode::FORBIDDEN, "host not allowed").into_response();
    }
    if let Some(origin) = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        && !state.origin_allowed(origin, host)
    {
        return (StatusCode::FORBIDDEN, "origin not allowed").into_response();
    }
    let endpoint = (!host.is_empty()).then(|| host.to_string());
    upgrade
        .max_message_size(conn::MAX_FRAME_BYTES)
        .on_upgrade(move |socket| conn::handle_ws(state, socket, endpoint))
}
