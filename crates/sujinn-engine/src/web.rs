//! 受控 Web 工具（web.fetch / web.search）。
//!
//! R0 的本地策略：只访问配置了 allowlist 的主机；生产只允许 HTTPS 默认端口；
//! 手工处理重定向并逐跳复检；拒绝私网/回环地址、受限响应大小和文本长度。
//! 网络请求在独立线程里创建 blocking client，避免在 Tokio 运行时内创建
//! reqwest blocking 运行时。
//!
//! 这不是 design-v2 中的原生网络代理：Android 侧的域名 allowlist/审计代理
//! 仍需接入；本模块只提供同口径的本地策略和可测试的固定工具。

use std::io::Read;
use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;

use regex::Regex;
use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::redirect::Policy;
use serde_json::{Value, json};

use crate::tools::{ToolError, ToolResult};

pub const DEFAULT_MAX_BYTES: u64 = 1_000_000;
pub const DEFAULT_MAX_CHARS: usize = 50_000;
pub const DEFAULT_MAX_REDIRECTS: usize = 3;
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_QUERY_CHARS: usize = 500;

#[derive(Debug, Clone)]
pub struct WebConfig {
    allow_hosts: Vec<String>,
    search: Option<SearchConfig>,
    max_bytes: u64,
    max_chars: usize,
    max_redirects: usize,
    timeout: Duration,
    /// 仅测试构造器可设为 true；生产路径永远为 false。
    allow_loopback_http: bool,
}

#[derive(Debug, Clone)]
struct SearchConfig {
    endpoint: Url,
    api_key_env: Option<String>,
    max_results: usize,
}

impl WebConfig {
    /// `allow_hosts` 为主机名或 IP；匹配其本身及任意子域名。
    pub fn new(allow_hosts: impl IntoIterator<Item = String>) -> ToolResult<Self> {
        let mut hosts = Vec::new();
        for raw in allow_hosts {
            let host = normalize_host(&raw)?;
            if !hosts.contains(&host) {
                hosts.push(host);
            }
        }
        Ok(Self {
            allow_hosts: hosts,
            search: None,
            max_bytes: DEFAULT_MAX_BYTES,
            max_chars: DEFAULT_MAX_CHARS,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            timeout: DEFAULT_TIMEOUT,
            allow_loopback_http: false,
        })
    }

    /// 配置搜索端点；端点主机必须在 allowlist 内。
    pub fn with_search(mut self, endpoint: &str, api_key_env: Option<&str>) -> ToolResult<Self> {
        let url = Url::parse(endpoint)
            .map_err(|error| ToolError::InvalidInput(format!("invalid search URL: {error}")))?;
        let host = url
            .host_str()
            .ok_or_else(|| ToolError::InvalidInput("search URL has no host".into()))?;
        if !self.host_allowed(host) {
            return Err(ToolError::InvalidInput(format!(
                "search host {host} is not in web allowlist"
            )));
        }
        self.check_scheme_and_port(&url)?;
        self.search = Some(SearchConfig {
            endpoint: url,
            api_key_env: api_key_env
                .filter(|name| !name.trim().is_empty())
                .map(str::to_string),
            max_results: 5,
        });
        Ok(self)
    }

    pub fn with_limits(
        mut self,
        max_bytes: u64,
        max_chars: usize,
        max_redirects: usize,
        timeout: Duration,
    ) -> Self {
        self.max_bytes = max_bytes.max(1024);
        self.max_chars = max_chars.max(1);
        self.max_redirects = max_redirects.min(10);
        self.timeout = timeout;
        self
    }

    pub fn allow_hosts(&self) -> &[String] {
        &self.allow_hosts
    }

    #[cfg(test)]
    fn allow_loopback_http(mut self) -> Self {
        self.allow_loopback_http = true;
        self
    }

    fn host_allowed(&self, host: &str) -> bool {
        let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
        self.allow_hosts
            .iter()
            .any(|allowed| host == *allowed || host.ends_with(&format!(".{allowed}")))
    }

    fn check_scheme_and_port(&self, url: &Url) -> ToolResult<()> {
        let host = url
            .host_str()
            .ok_or_else(|| ToolError::InvalidInput("URL has no host".into()))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(ToolError::InvalidInput(
                "URLs with credentials are not allowed".into(),
            ));
        }
        let port = url.port_or_known_default();
        match url.scheme() {
            "https" if port == Some(443) => {}
            "http" if self.allow_loopback_http && host_is_loopback(host) && port.is_some() => {
                return Ok(());
            }
            "https" => {
                return Err(ToolError::InvalidInput(
                    "web URLs must use the default HTTPS port".into(),
                ));
            }
            _ => {
                return Err(ToolError::InvalidInput("web URLs must use HTTPS".into()));
            }
        }
        Ok(())
    }

    fn check_url(&self, url: &Url) -> ToolResult<()> {
        let host = url
            .host_str()
            .ok_or_else(|| ToolError::InvalidInput("URL has no host".into()))?;
        if !self.host_allowed(host) {
            return Err(ToolError::InvalidInput(format!(
                "host {host} is not in web allowlist"
            )));
        }
        self.check_scheme_and_port(url)?;
        let port = url
            .port_or_known_default()
            .ok_or_else(|| ToolError::InvalidInput("URL has no port".into()))?;
        check_addresses(host, port, self.allow_loopback_http)?;
        Ok(())
    }
}

/// 受控 Web 客户端。构造时不创建网络资源；每次调用在独立线程中创建 client。
#[derive(Debug, Clone)]
pub struct WebTools {
    config: WebConfig,
}

impl WebTools {
    pub fn new(config: WebConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &WebConfig {
        &self.config
    }

    pub fn fetch(&self, raw_url: &str) -> ToolResult<Value> {
        let config = self.config.clone();
        let raw_url = raw_url.to_string();
        run_blocking(move |client| fetch_with(&config, client, &raw_url))
    }

    pub fn search(&self, query: &str, count: Option<usize>) -> ToolResult<Value> {
        let config = self.config.clone();
        let query = query.to_string();
        run_blocking(move |client| search_with(&config, client, &query, count))
    }
}

fn run_blocking<T: Send + 'static>(
    operation: impl FnOnce(&Client) -> ToolResult<T> + Send + 'static,
) -> ToolResult<T> {
    std::thread::spawn(move || {
        let client = Client::builder()
            .redirect(Policy::none())
            .timeout(DEFAULT_TIMEOUT)
            .no_proxy()
            .build()
            .map_err(|error| ToolError::Unavailable(format!("cannot build web client: {error}")))?;
        operation(&client)
    })
    .join()
    .map_err(|_| ToolError::Unavailable("web worker thread panicked".into()))?
}

fn fetch_with(config: &WebConfig, client: &Client, raw_url: &str) -> ToolResult<Value> {
    let mut url = Url::parse(raw_url)
        .map_err(|error| ToolError::InvalidInput(format!("bad URL: {error}")))?;
    let mut redirects = 0usize;
    loop {
        config.check_url(&url)?;
        let response = client
            .get(url.clone())
            .header(
                ACCEPT,
                "text/html,application/xhtml+xml,application/json,text/plain;q=0.9,*/*;q=0.1",
            )
            .header("User-Agent", "sujinn-web/0.1")
            .timeout(config.timeout)
            .send()
            .map_err(|error| ToolError::Unavailable(format!("web fetch failed: {error}")))?;
        let status = response.status();
        if status.is_redirection() {
            if redirects >= config.max_redirects {
                return Err(ToolError::LimitExceeded(format!(
                    "web fetch exceeded {} redirects",
                    config.max_redirects
                )));
            }
            let location = response
                .headers()
                .get(LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(|| {
                    ToolError::Unavailable("redirect response has no Location header".into())
                })?;
            url = url
                .join(location)
                .map_err(|error| ToolError::InvalidInput(format!("bad redirect URL: {error}")))?;
            redirects += 1;
            continue;
        }
        if !status.is_success() {
            return Err(ToolError::Unavailable(format!(
                "web fetch returned HTTP {status}"
            )));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !is_text_content_type(&content_type) {
            return Err(ToolError::Unsupported(format!(
                "unsupported web content type: {content_type}"
            )));
        }
        let (body, mut truncated) = read_limited(response, config.max_bytes)?;
        let raw_text = String::from_utf8_lossy(&body).to_string();
        let is_html =
            content_type.starts_with("text/html") || content_type.starts_with("application/xhtml");
        let (title, text) = if is_html {
            html_to_text(&raw_text)
        } else {
            (None, raw_text)
        };
        let char_count = text.chars().count();
        let text = if char_count > config.max_chars {
            truncated = true;
            text.chars().take(config.max_chars).collect()
        } else {
            text
        };
        return Ok(json!({
            "url": raw_url,
            "final_url": url.to_string(),
            "status": status.as_u16(),
            "content_type": content_type,
            "title": title,
            "text": text,
            "chars": text.chars().count(),
            "truncated": truncated,
            "redirects": redirects,
        }));
    }
}

fn search_with(
    config: &WebConfig,
    client: &Client,
    query: &str,
    count: Option<usize>,
) -> ToolResult<Value> {
    if query.trim().is_empty() || query.chars().count() > MAX_QUERY_CHARS {
        return Err(ToolError::InvalidInput(format!(
            "query must be 1..={MAX_QUERY_CHARS} chars"
        )));
    }
    let search = config.search.as_ref().ok_or_else(|| {
        ToolError::Unavailable("web.search is not configured for this task".into())
    })?;
    config.check_url(&search.endpoint)?;
    let count = count.unwrap_or(search.max_results).clamp(1, 10);
    let mut request = client
        .post(search.endpoint.clone())
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json")
        .timeout(config.timeout)
        .json(&json!({"query": query, "count": count}));
    if let Some(key_env) = &search.api_key_env
        && let Ok(key) = std::env::var(key_env)
        && !key.trim().is_empty()
    {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .map_err(|error| ToolError::Unavailable(format!("web search failed: {error}")))?;
    if !response.status().is_success() {
        return Err(ToolError::Unavailable(format!(
            "web search returned HTTP {}",
            response.status()
        )));
    }
    let (body, _) = read_limited(response, config.max_bytes)?;
    let payload: Value = serde_json::from_slice(&body).map_err(|error| {
        ToolError::Unavailable(format!("web search returned invalid JSON: {error}"))
    })?;
    let items = payload
        .get("results")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::Unavailable("web search response has no results array".into()))?;
    let mut results = Vec::new();
    for item in items {
        let raw_url = item.get("url").and_then(Value::as_str).unwrap_or("");
        let Ok(parsed) = Url::parse(raw_url) else {
            continue;
        };
        let Some(host) = parsed.host_str() else {
            continue;
        };
        if !config.host_allowed(host) || config.check_scheme_and_port(&parsed).is_err() {
            continue;
        }
        results.push(json!({
            "title": truncate_chars(item.get("title").and_then(Value::as_str).unwrap_or(""), 300),
            "url": raw_url,
            "snippet": truncate_chars(item.get("snippet").and_then(Value::as_str).unwrap_or(""), 1000),
        }));
        if results.len() >= count {
            break;
        }
    }
    Ok(json!({
        "query": query,
        "count": results.len(),
        "results": results,
    }))
}

fn read_limited(response: reqwest::blocking::Response, limit: u64) -> ToolResult<(Vec<u8>, bool)> {
    let mut body = Vec::new();
    response
        .take(limit.saturating_add(1))
        .read_to_end(&mut body)?;
    let truncated = body.len() as u64 > limit;
    if truncated {
        body.truncate(limit as usize);
    }
    Ok((body, truncated))
}

fn is_text_content_type(content_type: &str) -> bool {
    content_type.starts_with("text/")
        || content_type.starts_with("application/json")
        || content_type.starts_with("application/xml")
        || content_type.starts_with("application/xhtml")
        || content_type.starts_with("application/javascript")
        || content_type.starts_with("application/x-javascript")
}

fn normalize_host(raw: &str) -> ToolResult<String> {
    let host = raw.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    if host.is_empty() {
        return Err(ToolError::InvalidInput(
            "web allowlist hosts must not be empty".into(),
        ));
    }
    if host.contains('/') || host.contains('*') || host.contains(' ') {
        return Err(ToolError::InvalidInput(format!(
            "invalid web allowlist host: {raw}"
        )));
    }
    Ok(host)
}

fn host_is_loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn check_addresses(host: &str, port: u16, allow_loopback: bool) -> ToolResult<()> {
    let addresses: Vec<IpAddr> = if let Ok(address) = host.parse::<IpAddr>() {
        vec![address]
    } else {
        (host, port)
            .to_socket_addrs()
            .map_err(|error| {
                ToolError::Unavailable(format!("cannot resolve web host {host}: {error}"))
            })?
            .map(|address| address.ip())
            .collect()
    };
    if addresses.is_empty() {
        return Err(ToolError::Unavailable(format!(
            "web host {host} resolved to no addresses"
        )));
    }
    for address in addresses {
        if !is_public_address(address) && !(allow_loopback && address.is_loopback()) {
            return Err(ToolError::InvalidInput(format!(
                "web host {host} resolves to a non-public address"
            )));
        }
    }
    Ok(())
}

fn is_public_address(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_documentation())
        }
        IpAddr::V6(v6) => {
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_multicast())
                && !(v6.segments()[0] == 0x2001 && v6.segments()[1] == 0x0db8)
        }
    }
}

fn truncate_chars(value: &str, limit: usize) -> String {
    if value.chars().count() <= limit {
        return value.to_string();
    }
    value.chars().take(limit).collect()
}

fn html_to_text(html: &str) -> (Option<String>, String) {
    let title = Regex::new(r"(?is)<title\b[^>]*>(.*?)</title\s*>")
        .ok()
        .and_then(|regex| regex.captures(html).map(|captures| captures[1].to_string()))
        .map(|value| {
            let tags = Regex::new(r"(?s)<[^>]*>").expect("static regex");
            let text = tags.replace_all(&value, " ");
            decode_entities(&text)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|value| !value.is_empty());

    let mut text = html.to_string();
    for pattern in [
        r"(?is)<script\b[^>]*>.*?</script\s*>",
        r"(?is)<style\b[^>]*>.*?</style\s*>",
        r"(?is)<noscript\b[^>]*>.*?</noscript\s*>",
        r"(?is)<!--.*?-->",
    ] {
        if let Ok(regex) = Regex::new(pattern) {
            text = regex.replace_all(&text, " ").into_owned();
        }
    }
    if let Ok(regex) = Regex::new(
        r"(?i)<\s*(?:br|/p|/div|/li|/tr|/h[1-6]|/section|/article|/header|/footer|/table)\b[^>]*>",
    ) {
        text = regex.replace_all(&text, "\n").into_owned();
    }
    if let Ok(regex) = Regex::new(r"(?s)<[^>]*>") {
        text = regex.replace_all(&text, " ").into_owned();
    }
    let decoded = decode_entities(&text);
    let mut normalized = String::new();
    for line in decoded.lines() {
        let collapsed = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            continue;
        }
        if !normalized.is_empty() {
            normalized.push('\n');
        }
        normalized.push_str(&collapsed);
    }
    (title, normalized)
}

fn decode_entities(text: &str) -> String {
    let Ok(regex) = Regex::new(r"&(#x[0-9a-fA-F]+|#[0-9]+|[a-zA-Z][a-zA-Z0-9]+);") else {
        return text.to_string();
    };
    regex
        .replace_all(text, |captures: &regex::Captures| {
            decode_entity(&captures[1]).unwrap_or_else(|| captures[0].to_string())
        })
        .into_owned()
}

fn decode_entity(entity: &str) -> Option<String> {
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        let value = u32::from_str_radix(hex, 16).ok()?;
        return char::from_u32(value).map(|character| character.to_string());
    }
    if let Some(decimal) = entity.strip_prefix('#') {
        let value = decimal.parse::<u32>().ok()?;
        return char::from_u32(value).map(|character| character.to_string());
    }
    let value = match entity {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "copy" => "©",
        "reg" => "®",
        "hellip" => "…",
        "mdash" => "—",
        "ndash" => "–",
        "lsquo" => "‘",
        "rsquo" => "’",
        "ldquo" => "“",
        "rdquo" => "”",
        _ => return None,
    };
    Some(value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn html_extraction_drops_scripts_and_keeps_text() {
        let (title, text) = html_to_text(
            "<html><head><title> 票据 &amp; 报告 </title><style>.x{}</style></head>\
             <body><script>alert('no')</script><h1>标题</h1><p>第一行&nbsp;内容</p></body></html>",
        );
        assert_eq!(title.as_deref(), Some("票据 & 报告"));
        assert!(text.contains("标题"));
        assert!(text.contains("第一行 内容"));
        assert!(!text.contains("alert"));
    }

    #[test]
    fn host_allowlist_matches_subdomains() {
        let config = WebConfig::new(["example.com".to_string()]).unwrap();
        assert!(config.host_allowed("example.com"));
        assert!(config.host_allowed("docs.example.com"));
        assert!(!config.host_allowed("badexample.com"));
        assert!(!config.host_allowed("example.com.evil.test"));
    }

    #[test]
    fn public_address_filter_rejects_private_targets() {
        assert!(!is_public_address("127.0.0.1".parse().unwrap()));
        assert!(!is_public_address("10.0.0.1".parse().unwrap()));
        assert!(!is_public_address("192.168.1.10".parse().unwrap()));
        assert!(!is_public_address("::1".parse().unwrap()));
        assert!(is_public_address("8.8.8.8".parse().unwrap()));
        assert!(is_public_address("2606:4700:4700::1111".parse().unwrap()));
    }

    #[test]
    fn fetch_follows_an_allowed_relative_redirect() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let server_requests = requests.clone();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let mut stream = stream.unwrap();
                let mut buffer = [0u8; 2048];
                let _ = Read::read(&mut stream, &mut buffer);
                let response = if server_requests.fetch_add(1, Ordering::SeqCst) == 0 {
                    "HTTP/1.1 302 Found\r\nLocation: /final\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    let body = "<html><title>Hi</title><body>Hello</body></html>";
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                };
                let _ = stream.write_all(response.as_bytes());
            }
        });
        let config = WebConfig::new([address.ip().to_string()])
            .unwrap()
            .allow_loopback_http();
        let tools = WebTools::new(config);
        let response = tools.fetch(&format!("http://{address}/")).unwrap();
        server.join().unwrap();
        assert_eq!(requests.load(Ordering::SeqCst), 2);
        assert_eq!(response["final_url"], format!("http://{address}/final"));
        assert_eq!(response["title"], "Hi");
        assert!(response["text"].as_str().unwrap().contains("Hello"));
        assert_eq!(response["redirects"], 1);
    }

    #[test]
    fn loopback_http_is_denied_without_the_test_override() {
        let config = WebConfig::new(["127.0.0.1".to_string()]).unwrap();
        let tools = WebTools::new(config);
        let error = tools.fetch("http://127.0.0.1:1/").unwrap_err();
        assert!(matches!(error, ToolError::InvalidInput(_)));
    }

    #[test]
    fn search_endpoint_must_be_allowlisted() {
        let config = WebConfig::new(["example.com".to_string()]).unwrap();
        assert!(
            config
                .clone()
                .with_search("https://api.example.com/search", None)
                .is_ok()
        );
        assert!(
            config
                .with_search("https://api.other.example/search", None)
                .is_err()
        );
    }

    #[test]
    fn search_filters_results_to_the_allowlist() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4096];
            let _ = Read::read(&mut stream, &mut buffer);
            let body = serde_json::json!({
                "results": [
                    {"title": "Allowed", "url": "https://example.com/a", "snippet": "ok"},
                    {"title": "Other", "url": "https://evil.test/b", "snippet": "no"}
                ]
            })
            .to_string();
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            stream.write_all(response.as_bytes()).unwrap();
        });
        let config = WebConfig::new(["127.0.0.1".to_string(), "example.com".to_string()])
            .unwrap()
            .allow_loopback_http()
            .with_search(&format!("http://{address}/search"), None)
            .unwrap();
        let tools = WebTools::new(config);
        let result = tools.search("test", None).unwrap();
        server.join().unwrap();
        assert_eq!(result["count"], 1);
        assert_eq!(result["results"][0]["url"], "https://example.com/a");
    }

    #[test]
    fn search_without_configuration_is_unavailable() {
        let config = WebConfig::new(["example.com".to_string()]).unwrap();
        let tools = WebTools::new(config);
        let error = tools.search("test", None).unwrap_err();
        assert!(matches!(error, ToolError::Unavailable(_)));
    }
}
