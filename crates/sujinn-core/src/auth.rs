//! 设备令牌与配对票据。
//!
//! Ported from Orca <https://github.com/stablyai/orca> @3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c,
//! `src/main/runtime/rpc/server/pairing/pairing-ticket-exchange.ts`, `device-token-hash.ts`
//! and `device-registry.ts`.
//!
//! Copyright (c) 2026 Lovecast Inc. Licensed under the MIT License; see `licenses/orca-LICENSE.txt`.
//!
//! Changes: translated to Rust; a pending device row is created together with its offer;
//! E2EE, device keys, delegation and caller scopes are not ported.
//!
//! 规则（照 Orca）：
//! - 令牌落库只存 SHA-256。
//! - 配对票据在窗口内（默认 10 分钟）有效。
//! - 客户端用自己的设备令牌换票；换票后票据继续可用，直到客户端首次用新令牌登录，那次登录让票据作废。
//! - 每个请求前复查凭据版本，撤销和换票立即生效。

use std::sync::Arc;
use std::time::Duration;

use rand::Rng;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use thiserror::Error;

use crate::{CoreError, Db, Result, now_ms};

/// 配对票据的默认有效期。
pub const DEFAULT_OFFER_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum AuthError {
    #[error("not a pairing ticket")]
    NotATicket,
    #[error("the pairing ticket was already exchanged")]
    TicketAlreadyExchanged,
    #[error("the pairing window is closed")]
    TicketWindowClosed,
    #[error("the device token is already in use")]
    DeviceTokenInUse,
    #[error("invalid device token format")]
    InvalidDeviceToken,
    #[error("device not found")]
    DeviceNotFound,
}

#[derive(Debug, Error)]
pub enum ExchangeError {
    #[error(transparent)]
    Store(#[from] CoreError),
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
    #[error(transparent)]
    Auth(#[from] AuthError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub label: Option<String>,
    pub created_at: i64,
    pub last_seen_at: Option<i64>,
    pub revoked_at: Option<i64>,
    pub credential_revision: i64,
}

/// 一张配对票据和它对应的待认领设备。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub ticket: String,
    pub device_id: String,
    pub expires_at: i64,
}

/// 一条已认证连接的身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    /// 本机连接，持有运行时令牌。
    Local,
    /// 服务端拉起的本机 Agent 进程（例如主 Bot 的 MCP 服务器），只能调编排方法。
    Agent { name: String },
    /// 已配对设备。
    Device { id: String, revision: i64 },
    /// 持配对票据的连接，只能换票。
    Ticket { device_id: String, revision: i64 },
}

impl Principal {
    pub fn device_id(&self) -> Option<&str> {
        match self {
            Principal::Local | Principal::Agent { .. } => None,
            Principal::Device { id, .. } => Some(id),
            Principal::Ticket { device_id, .. } => Some(device_id),
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Principal::Local => "local",
            Principal::Agent { .. } => "agent",
            Principal::Device { .. } => "device",
            Principal::Ticket { .. } => "ticket",
        }
    }
}

/// 生成 `bytes` 字节的随机数，十六进制编码。
pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// 令牌的 SHA-256，十六进制编码。
pub fn hash_token(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

/// 常量时间比较一个令牌和它已存的哈希。
pub fn token_matches(token: &str, stored_hash: &str) -> bool {
    hash_token(token)
        .as_bytes()
        .ct_eq(stored_hash.as_bytes())
        .into()
}

/// 设备令牌的格式：48 到 128 个小写十六进制字符。
pub fn is_device_token(value: &str) -> bool {
    (48..=128).contains(&value.len())
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// 设备标签：去掉控制字符和双向字符，空白合并，截到 64 个字符。
pub fn sanitize_label(value: &str) -> Option<String> {
    let cleaned: String = value
        .chars()
        .filter(|c| !c.is_control() && !is_bidi_or_format(*c))
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned: String = cleaned.chars().take(64).collect();
    (!cleaned.is_empty()).then_some(cleaned)
}

fn is_bidi_or_format(c: char) -> bool {
    // 双向控制符、零宽字符、变体选择符等不可见格式字符。
    matches!(c as u32,
        0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF
        | 0x00AD | 0x061C | 0x180E | 0xE0000..=0xE0FFF)
}

#[derive(Clone)]
pub struct AuthStore {
    db: Arc<Db>,
}

impl AuthStore {
    pub fn new(db: Arc<Db>) -> Self {
        Self { db }
    }

    /// 生成一张配对票据和它对应的待认领设备。
    pub fn create_offer(&self, label: Option<&str>, ttl: Duration) -> Result<Offer> {
        let id = uuid::Uuid::new_v4().to_string();
        let device_id = uuid::Uuid::new_v4().to_string();
        let ticket = random_hex(32);
        let now = now_ms();
        let expires_at = now + ttl.as_millis() as i64;
        // 待认领设备先放一个永远不会泄露的占位哈希。
        let placeholder = hash_token(&random_hex(32));
        let label = label.and_then(sanitize_label);
        self.db.with(|conn| {
            conn.execute(
                "INSERT INTO devices (id, label, token_hash, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![device_id, label, placeholder, now],
            )?;
            conn.execute(
                "INSERT INTO pairing_offers (id, ticket_hash, device_id, created_at, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, hash_token(&ticket), device_id, now, expires_at],
            )?;
            Ok(())
        })?;
        Ok(Offer {
            id,
            ticket,
            device_id,
            expires_at,
        })
    }

    /// 客户端用票据换自己的设备令牌。
    pub fn exchange_ticket(
        &self,
        ticket: &str,
        device_token: &str,
        label: Option<&str>,
    ) -> std::result::Result<Device, ExchangeError> {
        if !is_device_token(device_token) {
            return Err(AuthError::InvalidDeviceToken.into());
        }
        let ticket_hash = hash_token(ticket);
        let token_hash = hash_token(device_token);
        let label = label.and_then(sanitize_label);
        let now = now_ms();
        self.db.try_with(|conn| {
            let offer: Option<(String, i64, Option<i64>)> = conn
                .query_row(
                    "SELECT device_id, expires_at, exchanged_at FROM pairing_offers WHERE ticket_hash = ?1",
                    params![ticket_hash],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            let Some((device_id, expires_at, exchanged_at)) = offer else {
                return Err(AuthError::NotATicket.into());
            };
            if exchanged_at.is_some() {
                return Err(AuthError::TicketAlreadyExchanged.into());
            }
            if now > expires_at {
                return Err(AuthError::TicketWindowClosed.into());
            }
            let taken: Option<String> = conn
                .query_row(
                    "SELECT id FROM devices WHERE token_hash = ?1",
                    params![token_hash],
                    |row| row.get(0),
                )
                .optional()?;
            if taken.is_some() {
                return Err(AuthError::DeviceTokenInUse.into());
            }
            conn.execute(
                "UPDATE pairing_offers SET exchanged_at = ?1 WHERE ticket_hash = ?2",
                params![now, ticket_hash],
            )?;
            conn.execute(
                "UPDATE devices SET token_hash = ?1, label = COALESCE(?2, label) WHERE id = ?3",
                params![token_hash, label, device_id],
            )?;
            device_in(conn, &device_id)?.ok_or_else(|| AuthError::DeviceNotFound.into())
        })
    }

    /// 校验一个令牌：设备令牌或配对票据。无效、已撤销、过期或作废都返回 `None`。
    ///
    /// 设备首次用它自己的令牌登录时，对应的票据作废，凭据版本加一。
    pub fn authenticate(&self, token: &str) -> Result<Option<Principal>> {
        let token_hash = hash_token(token);
        let now = now_ms();
        self.db.with(|conn| {
            let device: Option<(String, i64, Option<i64>, Option<i64>)> = conn
                .query_row(
                    "SELECT id, credential_revision, last_seen_at, revoked_at FROM devices WHERE token_hash = ?1",
                    params![token_hash],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            if let Some((id, revision, last_seen, revoked)) = device {
                if revoked.is_some() {
                    return Ok(None);
                }
                if last_seen.is_none() {
                    conn.execute(
                        "UPDATE pairing_offers SET retired_at = ?1 WHERE device_id = ?2 AND retired_at IS NULL",
                        params![now, id],
                    )?;
                    conn.execute(
                        "UPDATE devices SET last_seen_at = ?1, credential_revision = credential_revision + 1 WHERE id = ?2",
                        params![now, id],
                    )?;
                    return Ok(Some(Principal::Device {
                        id,
                        revision: revision + 1,
                    }));
                }
                conn.execute(
                    "UPDATE devices SET last_seen_at = ?1 WHERE id = ?2",
                    params![now, id],
                )?;
                return Ok(Some(Principal::Device { id, revision }));
            }

            let offer: Option<(String, i64, i64, Option<i64>)> = conn
                .query_row(
                    "SELECT o.device_id, o.expires_at, d.credential_revision, o.retired_at
                     FROM pairing_offers o JOIN devices d ON d.id = o.device_id
                     WHERE o.ticket_hash = ?1",
                    params![token_hash],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )
                .optional()?;
            let Some((device_id, expires_at, revision, retired)) = offer else {
                return Ok(None);
            };
            if retired.is_some() || now > expires_at {
                return Ok(None);
            }
            Ok(Some(Principal::Ticket {
                device_id,
                revision,
            }))
        })
    }

    /// 每个请求前复查：设备是否被撤销、凭据版本是否变化、票据是否作废。
    pub fn revalidate(&self, principal: &Principal) -> Result<bool> {
        match principal {
            Principal::Local | Principal::Agent { .. } => Ok(true),
            Principal::Device { id, revision } => self.db.with(|conn| {
                let row: Option<(i64, Option<i64>)> = conn
                    .query_row(
                        "SELECT credential_revision, revoked_at FROM devices WHERE id = ?1",
                        params![id],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                Ok(matches!(row, Some((rev, None)) if rev == *revision))
            }),
            Principal::Ticket {
                device_id,
                revision,
            } => self.db.with(|conn| {
                let row: Option<(i64, Option<i64>, i64, Option<i64>)> = conn
                    .query_row(
                        "SELECT o.expires_at, o.retired_at, d.credential_revision, d.revoked_at
                         FROM pairing_offers o JOIN devices d ON d.id = o.device_id
                         WHERE o.device_id = ?1",
                        params![device_id],
                        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                    )
                    .optional()?;
                Ok(matches!(row, Some((expires_at, None, rev, None)) if rev == *revision && now_ms() <= expires_at))
            }),
        }
    }

    pub fn device(&self, device_id: &str) -> Result<Option<Device>> {
        self.db.with(|conn| device_in(conn, device_id))
    }

    pub fn list_devices(&self) -> Result<Vec<Device>> {
        self.db.with(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, label, created_at, last_seen_at, revoked_at, credential_revision FROM devices ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(Device {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    created_at: row.get(2)?,
                    last_seen_at: row.get(3)?,
                    revoked_at: row.get(4)?,
                    credential_revision: row.get(5)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    /// 撤销设备：令牌立即失效，票据作废。返回设备是否原本存在且未被撤销。
    pub fn revoke_device(&self, device_id: &str) -> Result<bool> {
        let now = now_ms();
        self.db.with(|conn| {
            let changed = conn.execute(
                "UPDATE devices SET revoked_at = ?1 WHERE id = ?2 AND revoked_at IS NULL",
                params![now, device_id],
            )?;
            conn.execute(
                "UPDATE pairing_offers SET retired_at = ?1 WHERE device_id = ?2 AND retired_at IS NULL",
                params![now, device_id],
            )?;
            Ok(changed > 0)
        })
    }
}

fn device_in(conn: &Connection, device_id: &str) -> Result<Option<Device>> {
    Ok(conn
        .query_row(
            "SELECT id, label, created_at, last_seen_at, revoked_at, credential_revision FROM devices WHERE id = ?1",
            params![device_id],
            |row| {
                Ok(Device {
                    id: row.get(0)?,
                    label: row.get(1)?,
                    created_at: row.get(2)?,
                    last_seen_at: row.get(3)?,
                    revoked_at: row.get(4)?,
                    credential_revision: row.get(5)?,
                })
            },
        )
        .optional()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> AuthStore {
        AuthStore::new(Arc::new(Db::open_in_memory().unwrap()))
    }

    fn device_token() -> String {
        random_hex(32)
    }

    #[test]
    fn ticket_exchange_keeps_the_ticket_until_the_first_device_sign_in() {
        let store = store();
        let offer = store
            .create_offer(Some("laptop"), DEFAULT_OFFER_TTL)
            .unwrap();
        assert_eq!(offer.ticket.len(), 64);

        // 票据本身可以登录，但只能算 ticket 身份。
        let principal = store.authenticate(&offer.ticket).unwrap().unwrap();
        assert_eq!(principal.kind(), "ticket");
        assert!(matches!(principal, Principal::Ticket { .. }));
        assert!(store.revalidate(&principal).unwrap());

        let token = device_token();
        let device = store
            .exchange_ticket(&offer.ticket, &token, Some("phone"))
            .unwrap();
        assert_eq!(device.id, offer.device_id);
        assert_eq!(device.label.as_deref(), Some("phone"));
        assert_eq!(device.last_seen_at, None);

        // 换票后、新令牌首次登录前，票据仍然可用。
        let ticket_principal = store.authenticate(&offer.ticket).unwrap().unwrap();
        assert_eq!(ticket_principal.kind(), "ticket");

        // 首次用设备令牌登录：票据作废，凭据版本加一。
        let device_principal = store.authenticate(&token).unwrap().unwrap();
        assert!(matches!(device_principal, Principal::Device { .. }));
        assert!(store.revalidate(&device_principal).unwrap());
        assert!(store.authenticate(&offer.ticket).unwrap().is_none());
        assert!(!store.revalidate(&ticket_principal).unwrap());

        // 之后票据不能再换。
        let error = store
            .exchange_ticket(&offer.ticket, &device_token(), None)
            .unwrap_err();
        assert!(matches!(
            error,
            ExchangeError::Auth(AuthError::TicketAlreadyExchanged)
        ));
    }

    #[test]
    fn tokens_are_stored_hashed_only() {
        let store = store();
        let offer = store.create_offer(None, DEFAULT_OFFER_TTL).unwrap();
        let token = device_token();
        store.exchange_ticket(&offer.ticket, &token, None).unwrap();
        let leaked: String = store
            .db
            .with(|conn| {
                Ok(conn.query_row(
                    "SELECT group_concat(token_hash, ' ') FROM devices",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(!leaked.contains(&token));
        assert!(!leaked.contains(&offer.ticket));
        assert!(leaked.contains(&hash_token(&token)));
    }

    #[test]
    fn expired_offers_cannot_be_used() {
        let store = store();
        let offer = store.create_offer(None, Duration::from_millis(1)).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert!(store.authenticate(&offer.ticket).unwrap().is_none());
        let error = store
            .exchange_ticket(&offer.ticket, &device_token(), None)
            .unwrap_err();
        assert!(matches!(
            error,
            ExchangeError::Auth(AuthError::TicketWindowClosed)
        ));
    }

    #[test]
    fn device_token_rules() {
        let store = store();
        let offer = store.create_offer(None, DEFAULT_OFFER_TTL).unwrap();
        for bad in ["short", &"g".repeat(64), &"A".repeat(64), &"0".repeat(129)] {
            let error = store.exchange_ticket(&offer.ticket, bad, None).unwrap_err();
            assert!(
                matches!(error, ExchangeError::Auth(AuthError::InvalidDeviceToken)),
                "{bad}"
            );
        }
        let token = device_token();
        store.exchange_ticket(&offer.ticket, &token, None).unwrap();

        let second = store.create_offer(None, DEFAULT_OFFER_TTL).unwrap();
        let error = store
            .exchange_ticket(&second.ticket, &token, None)
            .unwrap_err();
        assert!(matches!(
            error,
            ExchangeError::Auth(AuthError::DeviceTokenInUse)
        ));

        let error = store
            .exchange_ticket("not-a-ticket", &device_token(), None)
            .unwrap_err();
        assert!(matches!(error, ExchangeError::Auth(AuthError::NotATicket)));
    }

    #[test]
    fn revoked_devices_are_refused_immediately() {
        let store = store();
        let offer = store.create_offer(None, DEFAULT_OFFER_TTL).unwrap();
        let token = device_token();
        store.exchange_ticket(&offer.ticket, &token, None).unwrap();
        let principal = store.authenticate(&token).unwrap().unwrap();
        assert!(store.revalidate(&principal).unwrap());

        assert!(store.revoke_device(&offer.device_id).unwrap());
        assert!(!store.revoke_device(&offer.device_id).unwrap());
        assert!(!store.revalidate(&principal).unwrap());
        assert!(store.authenticate(&token).unwrap().is_none());
        assert!(
            store
                .device(&offer.device_id)
                .unwrap()
                .unwrap()
                .revoked_at
                .is_some()
        );
        assert_eq!(store.list_devices().unwrap().len(), 1);
    }

    #[test]
    fn labels_are_sanitized() {
        assert_eq!(
            sanitize_label("  my\u{200b} laptop \n"),
            Some("my laptop".into())
        );
        assert_eq!(sanitize_label("\u{202e}evil"), Some("evil".into()));
        assert_eq!(sanitize_label("   "), None);
        assert_eq!(
            sanitize_label(&"x".repeat(200)).unwrap().chars().count(),
            64
        );
    }

    #[test]
    fn device_token_format() {
        assert!(is_device_token(&"a".repeat(48)));
        assert!(is_device_token(&random_hex(32)));
        assert!(!is_device_token(&"a".repeat(47)));
        assert!(!is_device_token(&"A".repeat(64)));
    }

    #[test]
    fn token_matches_compares_against_the_hash() {
        let token = random_hex(32);
        let hash = hash_token(&token);
        assert!(token_matches(&token, &hash));
        assert!(!token_matches(&random_hex(32), &hash));
        assert!(!token_matches(&token, &hash_token("other")));
    }
}
