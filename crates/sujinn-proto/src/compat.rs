//! Ported from Orca <https://github.com/stablyai/orca> @3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c,
//! `src/shared/remote-runtime/protocol/protocol-compat.ts` and `protocol-version.ts`.
//!
//! Copyright (c) 2026 Lovecast Inc. Licensed under the MIT License; see `licenses/orca-LICENSE.txt`.
//!
//! Changes: translated to Rust; the mobile/desktop pair (`evaluateCompat`) is not ported;
//! the version constants and capability names are sujinn's own. Tests were written from the
//! branch table in the source; the upstream test file was not read.

/// 当前协议版本。
///
/// 升版本的条件：删除方法、增加必填参数、改变字段语义、帧格式或认证方式。
/// 可选字段、新方法、可忽略事件只算加法变更，不升版本。
pub const PROTOCOL_VERSION: u32 = 1;
/// 服务端能接受的最低客户端协议版本。
pub const MIN_COMPATIBLE_CLIENT_VERSION: u32 = 1;
/// 客户端能接受的最低服务端协议版本。
pub const MIN_COMPATIBLE_SERVER_VERSION: u32 = 1;

/// 客户端和服务端都支持聊天。
pub const CAP_CHAT: &str = "chat.v1";
/// 订阅可以带 `since` 游标补发事件。
pub const CAP_EVENTS_RESUME: &str = "events.resume.v1";
/// 配对时可以换票（客户端自生成设备令牌）。
pub const CAP_PAIRING_TICKET_EXCHANGE: &str = "pairing.ticket-exchange.v1";
/// 配对、设备令牌与撤销。
pub const CAP_PAIRING: &str = "pairing.v1";

/// 服务端公布的能力。
pub const SERVER_CAPABILITIES: &[&str] = &[
    CAP_CHAT,
    CAP_EVENTS_RESUME,
    CAP_PAIRING,
    CAP_PAIRING_TICKET_EXCHANGE,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// 客户端比服务端要求的最低版本旧。
    ClientTooOld,
    /// 服务端比客户端要求的最低版本旧。
    ServerTooOld,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatVerdict {
    Ok {
        client_protocol_version: u32,
        server_protocol_version: u32,
    },
    Blocked {
        reason: BlockReason,
        client_protocol_version: u32,
        server_protocol_version: u32,
        required_client_protocol_version: u32,
        required_server_protocol_version: u32,
    },
}

/// 双向检查客户端和服务端的协议版本。
///
/// 缺失的版本号按 0 处理，这样老服务端会得到明确的升级提示，而不是在不支持的方法上失败。
/// 不要求两端版本相等。
pub fn evaluate_compat(
    client_protocol_version: u32,
    min_compatible_server_protocol_version: u32,
    server_protocol_version: Option<u32>,
    server_min_compatible_client_protocol_version: Option<u32>,
) -> CompatVerdict {
    let server = server_protocol_version.unwrap_or(0);
    let required_client = server_min_compatible_client_protocol_version.unwrap_or(0);

    if client_protocol_version < required_client {
        return CompatVerdict::Blocked {
            reason: BlockReason::ClientTooOld,
            client_protocol_version,
            server_protocol_version: server,
            required_client_protocol_version: required_client,
            required_server_protocol_version: min_compatible_server_protocol_version,
        };
    }
    if server < min_compatible_server_protocol_version {
        return CompatVerdict::Blocked {
            reason: BlockReason::ServerTooOld,
            client_protocol_version,
            server_protocol_version: server,
            required_client_protocol_version: required_client,
            required_server_protocol_version: min_compatible_server_protocol_version,
        };
    }
    CompatVerdict::Ok {
        client_protocol_version,
        server_protocol_version: server,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_when_both_sides_meet_minimums() {
        assert_eq!(
            evaluate_compat(3, 2, Some(3), Some(2)),
            CompatVerdict::Ok {
                client_protocol_version: 3,
                server_protocol_version: 3,
            }
        );
    }

    #[test]
    fn ok_when_client_is_newer_than_server_requires() {
        assert_eq!(
            evaluate_compat(4, 2, Some(2), Some(2)),
            CompatVerdict::Ok {
                client_protocol_version: 4,
                server_protocol_version: 2,
            }
        );
    }

    #[test]
    fn blocked_when_client_is_too_old() {
        assert_eq!(
            evaluate_compat(1, 2, Some(3), Some(2)),
            CompatVerdict::Blocked {
                reason: BlockReason::ClientTooOld,
                client_protocol_version: 1,
                server_protocol_version: 3,
                required_client_protocol_version: 2,
                required_server_protocol_version: 2,
            }
        );
    }

    #[test]
    fn blocked_when_server_is_too_old() {
        assert_eq!(
            evaluate_compat(3, 2, Some(1), Some(1)),
            CompatVerdict::Blocked {
                reason: BlockReason::ServerTooOld,
                client_protocol_version: 3,
                server_protocol_version: 1,
                required_client_protocol_version: 1,
                required_server_protocol_version: 2,
            }
        );
    }

    #[test]
    fn missing_server_versions_count_as_zero() {
        assert_eq!(
            evaluate_compat(1, 1, None, None),
            CompatVerdict::Blocked {
                reason: BlockReason::ServerTooOld,
                client_protocol_version: 1,
                server_protocol_version: 0,
                required_client_protocol_version: 0,
                required_server_protocol_version: 1,
            }
        );
    }

    #[test]
    fn client_check_comes_before_server_check() {
        // 两边都不满足时，先报客户端过旧。
        match evaluate_compat(0, 2, Some(0), Some(1)) {
            CompatVerdict::Blocked { reason, .. } => assert_eq!(reason, BlockReason::ClientTooOld),
            other => panic!("unexpected verdict: {other:?}"),
        }
    }

    #[test]
    fn current_constants_are_compatible() {
        assert_eq!(
            evaluate_compat(
                PROTOCOL_VERSION,
                MIN_COMPATIBLE_SERVER_VERSION,
                Some(PROTOCOL_VERSION),
                Some(MIN_COMPATIBLE_CLIENT_VERSION),
            ),
            CompatVerdict::Ok {
                client_protocol_version: PROTOCOL_VERSION,
                server_protocol_version: PROTOCOL_VERSION,
            }
        );
    }
}
