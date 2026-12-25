//! 配对链接的编码与解析。
//!
//! 命令行链接：`sujinn://pair?endpoint=<ws-url>&ticket=<ticket>`。
//! 浏览器链接：`<web-base>/#pair=<编码后的命令行链接>`，配对信息放在 fragment 里，不进服务器日志和 Referer。

/// 解析后的配对目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairingTarget {
    /// 服务端的 RPC 地址，例如 `ws://127.0.0.1:8787/rpc`。
    pub endpoint: String,
    pub ticket: String,
}

/// 百分号编码：只保留 RFC 3986 的非保留字符。
pub fn percent_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// 百分号解码。转义不完整或结果不是 UTF-8 时返回 `None`。
pub fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = value.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

pub fn build_pairing_url(endpoint: &str, ticket: &str) -> String {
    format!(
        "sujinn://pair?endpoint={}&ticket={}",
        percent_encode(endpoint),
        percent_encode(ticket)
    )
}

pub fn parse_pairing_url(url: &str) -> Option<PairingTarget> {
    let rest = url.strip_prefix("sujinn://pair?")?;
    let mut endpoint = None;
    let mut ticket = None;
    for pair in rest.split('&') {
        let (key, value) = pair.split_once('=')?;
        match key {
            "endpoint" => endpoint = Some(percent_decode(value)?),
            "ticket" => ticket = Some(percent_decode(value)?),
            _ => {}
        }
    }
    Some(PairingTarget {
        endpoint: endpoint?,
        ticket: ticket?,
    })
}

pub fn build_web_url(base: &str, pairing_url: &str) -> String {
    format!(
        "{}/#pair={}",
        base.trim_end_matches('/'),
        percent_encode(pairing_url)
    )
}

/// 解析浏览器链接里的 `#pair=` fragment。
pub fn parse_web_url(url: &str) -> Option<PairingTarget> {
    let (_, fragment) = url.split_once("#pair=")?;
    parse_pairing_url(&percent_decode(fragment)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pairing_url_roundtrips() {
        let url = build_pairing_url("ws://box.tailnet.ts.net:8787/rpc", "abc123");
        assert_eq!(
            url,
            "sujinn://pair?endpoint=ws%3A%2F%2Fbox.tailnet.ts.net%3A8787%2Frpc&ticket=abc123"
        );
        assert_eq!(
            parse_pairing_url(&url),
            Some(PairingTarget {
                endpoint: "ws://box.tailnet.ts.net:8787/rpc".into(),
                ticket: "abc123".into(),
            })
        );
    }

    #[test]
    fn web_url_keeps_the_pairing_in_the_fragment() {
        let pairing = build_pairing_url("ws://127.0.0.1:8787/rpc", "t&cket=1");
        let web = build_web_url("http://127.0.0.1:8787/", &pairing);
        assert!(web.starts_with("http://127.0.0.1:8787/#pair="));
        // fragment 之前没有任何凭据。
        assert!(!web.split('#').next().unwrap().contains("ticket"));
        assert_eq!(
            parse_web_url(&web),
            Some(PairingTarget {
                endpoint: "ws://127.0.0.1:8787/rpc".into(),
                ticket: "t&cket=1".into(),
            })
        );
    }

    #[test]
    fn malformed_urls_are_rejected() {
        assert_eq!(parse_pairing_url("https://example.com"), None);
        assert_eq!(
            parse_pairing_url("sujinn://pair?endpoint=ws%3A%2F%2Fx"),
            None
        );
        assert_eq!(
            parse_pairing_url("sujinn://pair?endpoint=%ZZ&ticket=a"),
            None
        );
        assert_eq!(parse_web_url("http://127.0.0.1:8787/"), None);
    }

    #[test]
    fn percent_coding_handles_utf8_and_invalid_escapes() {
        assert_eq!(
            percent_decode(&percent_encode("你好 world")),
            Some("你好 world".into())
        );
        assert_eq!(percent_decode("%E4%BD"), None);
        assert_eq!(percent_decode("%FF"), None);
    }
}
