use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use sujinn_adapters::AgentAdapter;
use sujinn_core::memory::Memory;
use sujinn_core::{Db, EventLog, Paths, Secrets};
use tokio_util::sync::CancellationToken;

use crate::approval::Approvals;
use crate::auth::ServerAuth;
use crate::lead::Lead;
use crate::orchestrator::Orchestrator;

/// 同时打开的连接上限。
pub const MAX_CONNECTIONS: usize = 64;

/// 启动时定下的网络策略。
#[derive(Debug, Clone, Default)]
pub struct ServerOptions {
    /// 接受公网源地址。默认只接受 loopback、私网和 Tailscale 地址段。
    pub allow_public: bool,
    /// 对外公布的地址，例如 `https://sujinn.example.com`。
    pub public_url: Option<String>,
    pub allowed_origins: Vec<String>,
    pub allowed_hosts: Vec<String>,
}

/// 服务端共享状态。
pub struct AppState {
    pub paths: Paths,
    pub db: Arc<Db>,
    pub events: Arc<EventLog>,
    pub auth: Arc<ServerAuth>,
    pub started: Instant,
    pub options: ServerOptions,
    listen: Mutex<Option<SocketAddr>>,
    /// 可用于状态检查和调试的 Agent CLI 适配器。
    pub backends: Vec<Arc<dyn AgentAdapter>>,
    /// 主 Bot。
    pub lead: Arc<Lead>,
    /// 任务编排器。
    pub orchestrator: Arc<Orchestrator>,
    /// 六层记忆。
    pub memory: Arc<Memory>,
    /// 审批。
    pub approvals: Arc<Approvals>,
    /// 文件密钥。
    pub secrets: Arc<Secrets>,
    /// 设备 → 它当前打开的连接，用于撤销时立即断开。
    connections: Mutex<HashMap<String, Vec<(u64, CancellationToken)>>>,
    next_connection_id: AtomicUsize,
    /// 当前打开的连接数。
    active: AtomicUsize,
    /// 串行化带幂等键的副作用请求，避免同一个键并发执行两次。
    pub idem_lock: tokio::sync::Mutex<()>,
}

impl AppState {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        paths: Paths,
        db: Arc<Db>,
        events: Arc<EventLog>,
        auth: Arc<ServerAuth>,
        options: ServerOptions,
        backends: Vec<Arc<dyn AgentAdapter>>,
        lead: Arc<Lead>,
        orchestrator: Arc<Orchestrator>,
        memory: Arc<Memory>,
        approvals: Arc<Approvals>,
        secrets: Arc<Secrets>,
    ) -> Self {
        Self {
            paths,
            db,
            events,
            auth,
            started: Instant::now(),
            options,
            listen: Mutex::new(None),
            backends,
            lead,
            orchestrator,
            memory,
            approvals,
            secrets,
            connections: Mutex::new(HashMap::new()),
            next_connection_id: AtomicUsize::new(1),
            active: AtomicUsize::new(0),
            idem_lock: tokio::sync::Mutex::new(()),
        }
    }

    /// 占一个连接名额。超过上限时返回 `false`。
    pub fn try_acquire_connection(&self) -> bool {
        let previous = self.active.fetch_add(1, Ordering::SeqCst);
        if previous >= MAX_CONNECTIONS {
            self.active.fetch_sub(1, Ordering::SeqCst);
            return false;
        }
        true
    }

    pub fn release_connection(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }

    pub fn set_listen(&self, addr: SocketAddr) {
        *self.listen.lock().unwrap_or_else(|e| e.into_inner()) = Some(addr);
    }

    /// 本机访问用的 `host:port`。
    pub fn local_endpoint(&self) -> String {
        let listen = self.listen.lock().unwrap_or_else(|e| e.into_inner());
        match *listen {
            Some(addr) if addr.ip().is_unspecified() => {
                format!("127.0.0.1:{}", addr.port())
            }
            Some(addr) => addr.to_string(),
            None => "127.0.0.1:8787".to_string(),
        }
    }

    /// 浏览器入口的基地址。
    pub fn web_base(&self) -> String {
        match &self.options.public_url {
            Some(url) => url.trim_end_matches('/').to_string(),
            None => format!("http://{}", self.local_endpoint()),
        }
    }

    /// 源地址是否被接受：loopback、私网、Tailscale 地址段默认接受，公网要显式允许。
    pub fn source_allowed(&self, ip: IpAddr) -> bool {
        ip.is_loopback() || is_private_or_tailnet(ip) || self.options.allow_public
    }

    /// Host 头是否被接受。挡住把域名解析到本机的 DNS 重绑定。
    pub fn host_allowed(&self, host: &str) -> bool {
        let name = strip_port(host);
        if name.eq_ignore_ascii_case("localhost") {
            return true;
        }
        if let Ok(ip) = name.parse::<IpAddr>() {
            return self.source_allowed(ip);
        }
        // Tailscale MagicDNS 域名。
        if name.to_ascii_lowercase().ends_with(".ts.net") {
            return true;
        }
        if let Some(public) = &self.options.public_url
            && host_of(public).eq_ignore_ascii_case(name)
        {
            return true;
        }
        self.options
            .allowed_hosts
            .iter()
            .any(|allowed| allowed.eq_ignore_ascii_case(name))
    }

    /// 浏览器发起的 WebSocket 的 Origin 是否被接受：同源、对外公布的地址，或显式允许的地址。
    pub fn origin_allowed(&self, origin: &str, host: &str) -> bool {
        let Some((scheme, rest)) = origin.split_once("://") else {
            return false;
        };
        if scheme != "http" && scheme != "https" {
            return false;
        }
        let origin_host = rest.split('/').next().unwrap_or("");
        if origin_host.eq_ignore_ascii_case(host) {
            return true;
        }
        if let Some(public) = &self.options.public_url
            && host_of(public).eq_ignore_ascii_case(origin_host)
        {
            return true;
        }
        self.options.allowed_origins.iter().any(|o| o == origin)
    }

    /// 登记一条连接，返回它的编号，结束时用它注销。
    pub fn register_connection(&self, device_id: &str, token: CancellationToken) -> u64 {
        let id = self.next_connection_id.fetch_add(1, Ordering::SeqCst) as u64;
        self.connections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(device_id.to_string())
            .or_default()
            .push((id, token));
        id
    }

    pub fn unregister_connection(&self, device_id: &str, id: u64) {
        let mut connections = self.connections.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tokens) = connections.get_mut(device_id) {
            tokens.retain(|(other, _)| *other != id);
            if tokens.is_empty() {
                connections.remove(device_id);
            }
        }
    }

    /// 断开某个设备的所有连接。
    pub fn disconnect_device(&self, device_id: &str) {
        let tokens = self
            .connections
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(device_id);
        for (_, token) in tokens.into_iter().flatten() {
            token.cancel();
        }
    }
}

fn is_private_or_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_link_local()
                // 100.64.0.0/10，Tailscale 使用的 CGNAT 段。
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 0x40)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_or_tailnet(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            // fc00::/7 唯一本地地址，fe80::/10 链路本地。
            (first & 0xFE00) == 0xFC00 || (first & 0xFFC0) == 0xFE80
        }
    }
}

fn strip_port(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or(rest);
    }
    match host.rsplit_once(':') {
        Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => name,
        _ => host,
    }
}

fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, rest)| rest).unwrap_or(url);
    strip_port(rest.split('/').next().unwrap_or(rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(options: ServerOptions) -> AppState {
        use crate::approval::Approvals;
        use sujinn_adapters::{Adapters, StubAdapter};
        use sujinn_core::Secrets;
        use sujinn_core::memory::Memory;

        let db = Arc::new(Db::open_in_memory().unwrap());
        let events = Arc::new(EventLog::new(db.clone()));
        let auth = Arc::new(ServerAuth::new(db.clone()));
        let paths = Paths::resolve(Some(std::path::Path::new("/tmp/sujinn-test"))).unwrap();
        let memory = Arc::new(Memory::new(&paths, db.clone(), events.clone()));
        let approvals = Arc::new(Approvals::new(db.clone(), events.clone()));
        let secrets = Arc::new(Secrets::for_home(&paths.home));
        let stub: Arc<dyn AgentAdapter> = Arc::new(StubAdapter);
        let lead = Lead::spawn(
            stub.clone(),
            &paths,
            db.clone(),
            events.clone(),
            memory.clone(),
            secrets.clone(),
            None,
        );
        let adapters = Arc::new(Adapters::new(vec![stub.clone()]));
        let orchestrator = Orchestrator::spawn(
            paths.clone(),
            db.clone(),
            events.clone(),
            adapters,
            lead.clone(),
            memory.clone(),
            approvals.clone(),
            secrets.clone(),
        );
        AppState::new(
            paths,
            db,
            events,
            auth,
            options,
            vec![stub],
            lead,
            orchestrator,
            memory,
            approvals,
            secrets,
        )
    }

    #[tokio::test]
    async fn source_policy_defaults_to_loopback_private_and_tailnet() {
        let default_state = state(ServerOptions::default());
        for allowed in [
            "127.0.0.1",
            "::1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.5",
            "169.254.1.1",
            "100.101.102.103",
            "fd00::1",
            "fe80::1",
        ] {
            assert!(
                default_state.source_allowed(allowed.parse().unwrap()),
                "{allowed}"
            );
        }
        for refused in ["8.8.8.8", "203.0.113.1", "100.128.0.1", "2001:db8::1"] {
            assert!(
                !default_state.source_allowed(refused.parse().unwrap()),
                "{refused}"
            );
        }
        let open_state = state(ServerOptions {
            allow_public: true,
            ..Default::default()
        });
        assert!(open_state.source_allowed("203.0.113.1".parse().unwrap()));
    }

    #[tokio::test]
    async fn host_policy_blocks_dns_rebinding() {
        let state = state(ServerOptions::default());
        for allowed in [
            "127.0.0.1:8787",
            "localhost:8787",
            "[::1]:8787",
            "192.168.1.5:8787",
            "box.tailnet.ts.net:8787",
        ] {
            assert!(state.host_allowed(allowed), "{allowed}");
        }
        for refused in ["evil.example.com", "attacker.test:8787", "203.0.113.9"] {
            assert!(!state.host_allowed(refused), "{refused}");
        }
    }

    #[tokio::test]
    async fn origin_policy_allows_same_origin_only() {
        let state = state(ServerOptions {
            public_url: Some("https://sujinn.example.com".into()),
            allowed_origins: vec!["http://localhost:5173".into()],
            ..Default::default()
        });
        assert!(state.origin_allowed("http://127.0.0.1:8787", "127.0.0.1:8787"));
        assert!(state.origin_allowed("https://sujinn.example.com", "sujinn.example.com"));
        assert!(state.origin_allowed("http://localhost:5173", "127.0.0.1:8787"));
        for refused in [
            "http://evil.example.com",
            "null",
            "file://",
            "http://127.0.0.1:9999",
            "https://sujinn.example.com.evil.test",
        ] {
            assert!(
                !state.origin_allowed(refused, "127.0.0.1:8787"),
                "{refused}"
            );
        }
    }

    #[tokio::test]
    async fn disconnect_device_cancels_its_connections_only() {
        let state = state(ServerOptions::default());
        let a = CancellationToken::new();
        let b = CancellationToken::new();
        state.register_connection("d1", a.clone());
        let b_id = state.register_connection("d2", b.clone());
        state.disconnect_device("d1");
        assert!(a.is_cancelled());
        assert!(!b.is_cancelled());
        state.unregister_connection("d2", b_id);
        state.disconnect_device("d2");
        assert!(!b.is_cancelled());
    }

    #[tokio::test]
    async fn connection_limit_is_enforced() {
        let state = state(ServerOptions::default());
        for _ in 0..MAX_CONNECTIONS {
            assert!(state.try_acquire_connection());
        }
        assert!(!state.try_acquire_connection());
        state.release_connection();
        assert!(state.try_acquire_connection());
    }
}
