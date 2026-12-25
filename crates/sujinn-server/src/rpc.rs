//! RPC 方法分发。

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sujinn_core::auth::{AuthError, ExchangeError};
use sujinn_core::{Device, Principal};
use sujinn_proto::{Event, Frame, Resync, RpcError, methods::*, pairing};
use tokio::sync::{broadcast, mpsc};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::chat;
use crate::state::AppState;

/// 一条连接上最多同时订阅几次。
pub const MAX_SUBSCRIPTIONS: usize = 16;
/// 一次订阅最多补发多少条事件；超过就让客户端重新拉快照。
pub const MAX_REPLAY_EVENTS: i64 = 20_000;

pub struct Subscription {
    task: JoinHandle<()>,
}

/// 一条连接上的状态。
pub struct ConnCtx {
    /// 控制面：响应和重同步通知。
    pub outgoing: mpsc::Sender<Frame>,
    /// 数据面：事件。慢客户端只会堵住自己的订阅，不会堵住请求循环。
    pub data: mpsc::Sender<Frame>,
    pub stop: CancellationToken,
    pub subs: HashMap<String, Subscription>,
    pub principal: Principal,
    /// 客户端访问服务端用的 `host:port`（来自 Host 头）；本机 socket 连接为 `None`。
    pub endpoint: Option<String>,
}

impl Drop for ConnCtx {
    fn drop(&mut self) {
        self.stop.cancel();
        for (_, sub) in self.subs.drain() {
            sub.task.abort();
        }
    }
}

pub fn internal(error: impl std::fmt::Display) -> RpcError {
    RpcError::new("internal", error.to_string())
}

pub fn parse<T: DeserializeOwned>(params: Value) -> Result<T, RpcError> {
    serde_json::from_value(params).map_err(|e| RpcError::new("invalid_params", e.to_string()))
}

pub fn to_value<T: Serialize>(value: T) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(internal)
}

/// 每种身份能调哪些方法。
///
/// - `Local`（本机运行时令牌）：全部。
/// - `Device`（已配对设备）：除生成配对链接和列出设备外的全部。
/// - `Ticket`（持配对票据）：只能换票、查身份、看状态。
pub fn authorize(principal: &Principal, method: &str) -> Result<(), RpcError> {
    let allowed = match principal {
        Principal::Local => true,
        Principal::Agent { .. } => matches!(
            method,
            STATUS_GET
                | BOTS_LIST
                | BOTS_CREATE
                | BOTS_UPDATE
                | BOTS_ARCHIVE
                | PROJECTS_LIST
                | PROJECTS_ADD
                | PROJECTS_CONFIGURE
                | TASKS_LIST
                | TASKS_GET
                | TASKS_CREATE
                | TASKS_UPDATE_PLAN
                | TASKS_PAUSE
                | TASKS_RESUME
                | TASKS_CANCEL
                | TASKS_DIFF
                | TASKS_MERGE
                | SUBTASKS_GET
                | SUBTASKS_ACCEPT
                | SUBTASKS_RETRY
                | SUBTASKS_SEND
                | MEMORY_RECALL
                | MEMORY_WRITE
                | MEMORY_LESSONS_ADD
                | MEMORY_LIST
                | MEMORY_FORGET
                | MEMORY_CONSOLIDATE
                | SETTINGS_GET
                | SETTINGS_SET
                | SECRETS_STATUS
                | BACKENDS_STATUS
                | AUDIT_LIST
                | APPROVALS_LIST
                | APPROVALS_RESOLVE
        ),
        Principal::Device { .. } => !matches!(method, PAIRING_CREATE_OFFER | AUTH_LIST_DEVICES),
        Principal::Ticket { .. } => {
            matches!(method, PAIRING_EXCHANGE_TICKET | AUTH_WHOAMI | STATUS_GET)
        }
    };
    if allowed {
        Ok(())
    } else {
        Err(RpcError::new(
            "forbidden",
            format!("{method} is not available to this connection"),
        ))
    }
}

pub async fn dispatch(
    state: &Arc<AppState>,
    ctx: &mut ConnCtx,
    method: &str,
    params: Value,
    idem: Option<String>,
) -> Result<Value, RpcError> {
    authorize(&ctx.principal, method)?;
    // 每个请求前复查：撤销和换票立即生效。
    if !state.auth.revalidate(&ctx.principal) {
        return Err(RpcError::new(
            "unauthorized",
            "credentials changed; reconnect",
        ));
    }
    if let Some(key) = idem
        .as_deref()
        .filter(|key| !key.is_empty() && idempotent_method(method))
    {
        if key.len() > sujinn_core::idem::MAX_KEY_LEN {
            return Err(RpcError::new("invalid_params", "idem key is too long"));
        }
        // 同一个键的请求串行执行，避免两边都先查不到缓存。
        let _guard = state.idem_lock.lock().await;
        if method == CHAT_SEND {
            // chat.send 自己在事务里存结果，这里只负责加锁。
            return execute(state, ctx, method, params, idem).await;
        }
        if let Some(cached) = sujinn_core::idem::get(&state.db, key).map_err(internal)? {
            return Ok(cached);
        }
        let result = execute(state, ctx, method, params, None).await?;
        if let Err(error) = state
            .db
            .with(|conn| sujinn_core::idem::put(conn, key, &result))
        {
            tracing::warn!("cannot store the idempotency key {key}: {error}");
        }
        return Ok(result);
    }
    execute(state, ctx, method, params, idem).await
}

/// 有副作用、需要幂等缓存的请求。`chat.send` 在它自己的事务里存结果。
fn idempotent_method(method: &str) -> bool {
    matches!(
        method,
        CHAT_SEND
            | PAIRING_CREATE_OFFER
            | PAIRING_EXCHANGE_TICKET
            | AUTH_REVOKE_DEVICE
            | BOTS_CREATE
            | BOTS_UPDATE
            | BOTS_ARCHIVE
            | PROJECTS_ADD
            | PROJECTS_CONFIGURE
            | TASKS_CREATE
            | TASKS_UPDATE_PLAN
            | TASKS_PAUSE
            | TASKS_RESUME
            | TASKS_CANCEL
            | TASKS_DIFF
            | TASKS_MERGE
            | SUBTASKS_ACCEPT
            | SUBTASKS_RETRY
            | SUBTASKS_SEND
            | MEMORY_WRITE
            | MEMORY_LESSONS_ADD
            | MEMORY_FORGET
            | MEMORY_CONSOLIDATE
            | SETTINGS_SET
            | APPROVALS_RESOLVE
    )
}

async fn execute(
    state: &Arc<AppState>,
    ctx: &mut ConnCtx,
    method: &str,
    params: Value,
    idem: Option<String>,
) -> Result<Value, RpcError> {
    match method {
        STATUS_GET => status_get(state).await,
        CHAT_SEND => chat::send(state, params, idem),
        CHAT_HISTORY => chat::history(state, params),
        EVENTS_SUBSCRIBE => events_subscribe(state, ctx, params),
        EVENTS_UNSUBSCRIBE => events_unsubscribe(ctx, params),
        PAIRING_CREATE_OFFER => pairing_create_offer(state, ctx, params),
        PAIRING_EXCHANGE_TICKET => pairing_exchange_ticket(state, ctx, params),
        AUTH_WHOAMI => auth_whoami(state, ctx),
        AUTH_LIST_DEVICES => auth_list_devices(state),
        AUTH_REVOKE_DEVICE => auth_revoke_device(state, ctx, params),
        BOTS_LIST => state.orchestrator.bots_list(),
        BOTS_CREATE => state.orchestrator.bots_create(params),
        BOTS_UPDATE => state.orchestrator.bots_update(params),
        BOTS_ARCHIVE => state.orchestrator.bots_archive(params),
        PROJECTS_LIST => state.orchestrator.projects_list(),
        PROJECTS_ADD => state.orchestrator.projects_add(params),
        PROJECTS_CONFIGURE => state.orchestrator.projects_configure(params),
        TASKS_CREATE => state.orchestrator.tasks_create(params),
        TASKS_GET => state.orchestrator.tasks_get(params),
        TASKS_LIST => state.orchestrator.tasks_list(),
        TASKS_UPDATE_PLAN => state.orchestrator.tasks_update_plan(params),
        TASKS_PAUSE => state.orchestrator.tasks_pause(params),
        TASKS_RESUME => state.orchestrator.tasks_resume(params),
        TASKS_CANCEL => state.orchestrator.tasks_cancel(params),
        TASKS_DIFF => state.orchestrator.tasks_diff(params),
        TASKS_MERGE => state.orchestrator.tasks_merge(params),
        SUBTASKS_GET => state.orchestrator.subtasks_get(params),
        SUBTASKS_ACCEPT => state.orchestrator.subtasks_accept(params),
        SUBTASKS_RETRY => state.orchestrator.subtasks_retry(params),
        SUBTASKS_SEND => state.orchestrator.subtasks_send(params),
        MEMORY_RECALL => memory_recall(state, params).await,
        MEMORY_WRITE => memory_write(state, params).await,
        MEMORY_LESSONS_ADD => memory_lessons_add(state, params).await,
        MEMORY_LIST => memory_list(state, params),
        MEMORY_FORGET => memory_forget(state, params),
        MEMORY_CONSOLIDATE => memory_consolidate(state, params).await,
        SETTINGS_GET => settings_get(state, params),
        SETTINGS_SET => settings_set(state, ctx, params),
        SECRETS_STATUS => secrets_status(state, params),
        BACKENDS_STATUS => backends_status(state).await,
        AUDIT_LIST => audit_list(state, params),
        APPROVALS_LIST => approvals_list(state, params),
        APPROVALS_RESOLVE => approvals_resolve(state, ctx, params),
        other => Err(RpcError::new(
            "method_not_found",
            format!("unknown method: {other}"),
        )),
    }
}

async fn status_get(state: &Arc<AppState>) -> Result<Value, RpcError> {
    let backends = futures_util::future::join_all(state.backends.iter().map(|b| b.detect())).await;
    to_value(StatusGetResult {
        version: env!("CARGO_PKG_VERSION").to_string(),
        protocol: sujinn_proto::PROTOCOL_VERSION,
        home: state.paths.home.display().to_string(),
        uptime_secs: state.started.elapsed().as_secs(),
        lead: state.lead.backend_id().to_string(),
        backends,
        last_event_id: state.events.last_id().map_err(internal)?,
        messages: sujinn_core::messages::count(&state.db).map_err(internal)?,
    })
}

// ── M5：六层记忆 ─────────────────────────────────────────────────────

async fn memory_recall(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryRecallParams = parse(params)?;
    let result = state
        .memory
        .recall(&params.query, params.limit)
        .await
        .map_err(memory_error)?;
    to_value(result)
}

async fn memory_write(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryWriteParams = parse(params)?;
    // 通过 RPC/MCP 写入的语义事实视为用户明示（主 Bot 只在用户明确要求时调用）。
    let result = state
        .memory
        .write_semantic(
            &params.key,
            &params.value,
            params.confidence,
            sujinn_core::memory::USER_EXPLICIT,
        )
        .await
        .map_err(memory_error)?;
    to_value(result)
}

async fn memory_lessons_add(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryLessonsAddParams = parse(params)?;
    let result = state
        .memory
        .add_lesson(
            &params.rule,
            params.negative.as_deref(),
            params.category.as_deref(),
            sujinn_core::memory::USER_EXPLICIT,
        )
        .await
        .map_err(memory_error)?;
    to_value(result)
}

fn memory_list(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryListParams = parse(params)?;
    let result = state.memory.list(&params).map_err(memory_error)?;
    to_value(result)
}

fn memory_forget(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryForgetParams = parse(params)?;
    let result = state.memory.forget(&params).map_err(memory_error)?;
    to_value(result)
}

/// 记忆服务把参数错误报成 `CoreError::Invalid`；对客户端是 invalid_params。
pub(crate) fn memory_error(error: sujinn_core::CoreError) -> RpcError {
    match error {
        sujinn_core::CoreError::Invalid(message) => RpcError::new("invalid_params", message),
        other => internal(other),
    }
}

fn settings_get(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: SettingsGetParams = parse(params)?;
    if let Some(keys) = &params.keys {
        for key in keys {
            if sujinn_core::settings::known(key.trim()).is_none() {
                return Err(RpcError::new(
                    "invalid_params",
                    format!("unknown setting: {key}"),
                ));
            }
        }
    }
    let mut settings = Vec::new();
    for def in sujinn_core::settings::KNOWN {
        if let Some(keys) = &params.keys
            && !keys.iter().any(|key| key.trim() == def.key)
        {
            continue;
        }
        if let Some(prefix) = &params.prefix
            && !def.key.starts_with(prefix)
        {
            continue;
        }
        let stored = sujinn_core::settings::stored(&state.db, def.key).map_err(internal)?;
        let (value, updated_at, updated_by) = match stored {
            Some((value, updated_at, updated_by)) => (value, Some(updated_at), Some(updated_by)),
            None => (def.default.to_string(), None, None),
        };
        settings.push(SettingItem {
            key: def.key.to_string(),
            value,
            default: Some(def.default.to_string()),
            updated_at,
            updated_by,
        });
    }
    to_value(SettingsGetResult { settings })
}

fn settings_set(state: &Arc<AppState>, ctx: &ConnCtx, params: Value) -> Result<Value, RpcError> {
    let params: SettingsSetParams = parse(params)?;
    let key = params.key.trim().to_string();
    let Some(def) = sujinn_core::settings::known(&key) else {
        return Err(RpcError::new(
            "invalid_params",
            format!("unknown setting: {key}"),
        ));
    };
    let actor = principal_actor(&ctx.principal);
    let previous = sujinn_core::settings::get(&state.db, &key).map_err(internal)?;
    match &params.value {
        Some(value) => {
            let value = if matches!(def.kind, "enum" | "bool" | "int") {
                value.trim().to_string()
            } else {
                value.clone()
            };
            sujinn_core::settings::validate(&key, &value)
                .map_err(|error| RpcError::new("invalid_params", error.to_string()))?;
            sujinn_core::settings::set(&state.db, &key, &value, &actor).map_err(internal)?;
        }
        None => {
            sujinn_core::settings::remove(&state.db, &key, &actor).map_err(internal)?;
        }
    }
    let value = sujinn_core::settings::effective(&state.db, &key)
        .map_err(internal)?
        .unwrap_or_default();
    let effective_value = if params.value.is_some() {
        Some(value.clone())
    } else {
        Some(def.default.to_string())
    };
    let updated_at = sujinn_core::now_ms();
    if let Err(error) = state.events.append(
        KIND_SETTINGS_CHANGED,
        json!({
            "key": key,
            "value": effective_value,
            "previous": previous,
            "updated_by": actor,
        }),
    ) {
        tracing::warn!("cannot emit settings.changed: {error}");
    }
    to_value(SettingsSetResult {
        key,
        value: effective_value,
        previous,
        default: Some(def.default.to_string()),
        updated_at,
    })
}

fn secrets_status(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: SecretsStatusParams = parse(params)?;
    let statuses = state
        .secrets
        .statuses(params.names.as_deref())
        .map_err(|error| RpcError::new("invalid_params", error.to_string()))?;
    let secrets = statuses
        .into_iter()
        .map(|(name, set, source)| SecretStatus {
            name,
            set,
            source: source.to_string(),
        })
        .collect();
    to_value(SecretsStatusResult { secrets })
}

async fn backends_status(state: &Arc<AppState>) -> Result<Value, RpcError> {
    let backends = futures_util::future::join_all(state.backends.iter().map(|b| b.detect())).await;
    to_value(BackendsStatusResult { backends })
}

fn audit_list(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: AuditListParams = parse(params)?;
    let entries = sujinn_core::audit::list(
        &state.db,
        params.action.as_deref(),
        params.limit.unwrap_or(100),
    )
    .map_err(internal)?;
    to_value(AuditListResult { entries })
}

fn approvals_list(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: ApprovalListParams = parse(params)?;
    let approvals = state
        .approvals
        .list(
            params.status.as_deref(),
            params.task_id.as_deref(),
            params.limit.unwrap_or(100),
        )
        .map_err(memory_error)?;
    to_value(ApprovalListResult { approvals })
}

fn approvals_resolve(
    state: &Arc<AppState>,
    ctx: &ConnCtx,
    params: Value,
) -> Result<Value, RpcError> {
    let actor = principal_actor(&ctx.principal);
    state.orchestrator.approvals_resolve(params, &actor)
}

async fn memory_consolidate(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: MemoryConsolidateParams = parse(params)?;
    let result = state
        .memory
        .consolidate(params.mode.as_deref())
        .await
        .map_err(memory_error)?;
    to_value(result)
}

fn pairing_create_offer(
    state: &Arc<AppState>,
    ctx: &ConnCtx,
    params: Value,
) -> Result<Value, RpcError> {
    let params: PairingCreateOfferParams = parse(params)?;
    let ttl = Duration::from_secs(params.ttl_secs.unwrap_or(600).clamp(60, 3600));
    let offer = state
        .auth
        .store()
        .create_offer(params.label.as_deref(), ttl)
        .map_err(internal)?;

    let host = ctx
        .endpoint
        .clone()
        .unwrap_or_else(|| state.local_endpoint());
    let pairing_url = pairing::build_pairing_url(&format!("ws://{host}/rpc"), &offer.ticket);
    let base = match (&state.options.public_url, &ctx.endpoint) {
        (Some(public), _) => public.clone(),
        (None, Some(host)) => format!("http://{host}"),
        (None, None) => state.web_base(),
    };
    let web_url = pairing::build_web_url(&base, &pairing_url);

    audit(
        state,
        &ctx.principal,
        "pairing.offer_created",
        Some(&offer.id),
    );
    let _ = state.events.append(
        KIND_AUTH_PAIRED,
        json!({ "stage": "offer", "offer_id": offer.id, "expires_at": offer.expires_at }),
    );
    to_value(PairingCreateOfferResult {
        offer_id: offer.id,
        ticket: offer.ticket,
        pairing_url,
        web_url: Some(web_url),
        expires_at: offer.expires_at,
    })
}

fn pairing_exchange_ticket(
    state: &Arc<AppState>,
    ctx: &ConnCtx,
    params: Value,
) -> Result<Value, RpcError> {
    let params: PairingExchangeTicketParams = parse(params)?;
    match state.auth.store().exchange_ticket(
        &params.ticket,
        &params.device_token,
        params.label.as_deref(),
    ) {
        Ok(device) => {
            audit(
                state,
                &ctx.principal,
                "pairing.ticket_exchanged",
                Some(&device.id),
            );
            let _ = state.events.append(
                KIND_AUTH_PAIRED,
                json!({ "stage": "exchanged", "device_id": device.id }),
            );
            to_value(PairingExchangeTicketResult {
                device_id: device.id,
            })
        }
        Err(ExchangeError::Auth(error)) => Err(RpcError::new(auth_code(&error), error.to_string())),
        Err(ExchangeError::Store(error)) => Err(internal(error)),
        Err(ExchangeError::Db(error)) => Err(internal(error)),
    }
}

fn auth_code(error: &AuthError) -> &'static str {
    match error {
        AuthError::NotATicket => "not_a_ticket",
        AuthError::TicketAlreadyExchanged => "ticket_already_exchanged",
        AuthError::TicketWindowClosed => "ticket_window_closed",
        AuthError::DeviceTokenInUse => "device_token_in_use",
        AuthError::InvalidDeviceToken => "invalid_device_token",
        AuthError::DeviceNotFound => "device_not_found",
    }
}

fn auth_whoami(state: &Arc<AppState>, ctx: &ConnCtx) -> Result<Value, RpcError> {
    let device = match ctx.principal.device_id() {
        Some(id) => state.auth.store().device(id).map_err(internal)?.map(record),
        None => None,
    };
    to_value(AuthWhoamiResult {
        principal: ctx.principal.kind().to_string(),
        device,
    })
}

fn auth_list_devices(state: &Arc<AppState>) -> Result<Value, RpcError> {
    let devices = state
        .auth
        .store()
        .list_devices()
        .map_err(internal)?
        .into_iter()
        .map(record)
        .collect();
    to_value(AuthListDevicesResult { devices })
}

fn auth_revoke_device(
    state: &Arc<AppState>,
    ctx: &ConnCtx,
    params: Value,
) -> Result<Value, RpcError> {
    let params: AuthRevokeDeviceParams = parse(params)?;
    if let Principal::Device { id, .. } = &ctx.principal
        && id != &params.device_id
    {
        return Err(RpcError::new(
            "forbidden",
            "a device may only revoke itself",
        ));
    }
    let revoked = state
        .auth
        .store()
        .revoke_device(&params.device_id)
        .map_err(internal)?;
    if !revoked {
        return Err(RpcError::new(
            "device_not_found",
            "no active device with this id",
        ));
    }
    audit(
        state,
        &ctx.principal,
        "auth.device_revoked",
        Some(&params.device_id),
    );
    let _ = state
        .events
        .append(KIND_AUTH_REVOKED, json!({ "device_id": params.device_id }));
    state.disconnect_device(&params.device_id);
    Ok(Value::Null)
}

fn record(device: Device) -> DeviceRecord {
    DeviceRecord {
        id: device.id,
        label: device.label,
        created_at: device.created_at,
        last_seen_at: device.last_seen_at,
        revoked_at: device.revoked_at,
    }
}

fn principal_actor(principal: &Principal) -> String {
    match principal {
        Principal::Local => "local".to_string(),
        Principal::Agent { name } => format!("agent:{name}"),
        Principal::Device { id, .. } => format!("device:{id}"),
        Principal::Ticket { device_id, .. } => format!("ticket:{device_id}"),
    }
}

fn audit(state: &AppState, principal: &Principal, action: &str, target: Option<&str>) {
    let actor = principal_actor(principal);
    if let Err(error) = sujinn_core::audit(&state.db, &actor, action, target) {
        tracing::warn!("audit write failed: {error}");
    }
}

fn events_subscribe(
    state: &Arc<AppState>,
    ctx: &mut ConnCtx,
    params: Value,
) -> Result<Value, RpcError> {
    let params: EventsSubscribeParams = parse(params)?;
    if ctx.subs.len() >= MAX_SUBSCRIPTIONS {
        return Err(RpcError::new(
            "limit_exceeded",
            "too many subscriptions on this connection",
        ));
    }
    // 先订阅实时流，再读日志补发：两者之间新写入的事件会同时出现在两边，靠序号去重。
    let mut rx = state.events.subscribe();
    let last = state.events.last_id().map_err(internal)?;
    if let Some(since) = params.since {
        if since > last {
            // 客户端的游标比日志还新：服务端换过库或从备份恢复过。客户端应重新拉快照。
            return Err(
                RpcError::new("resync_required", "cursor is ahead of the event log")
                    .with_data(json!({ "last_event_id": last })),
            );
        }
        if last - since > MAX_REPLAY_EVENTS {
            return Err(
                RpcError::new("resync_required", "too many events to replay")
                    .with_data(json!({ "last_event_id": last })),
            );
        }
    }
    let mut cursor = params.since.unwrap_or(last);
    let kinds = params.kinds;
    let control = ctx.outgoing.clone();
    let data = ctx.data.clone();
    let stop = ctx.stop.child_token();
    let events = state.events.clone();

    let id = Uuid::new_v4().to_string();
    let task = tokio::spawn(async move {
        loop {
            // 补发到日志末尾。实时流跟不上（lag）时也回到这里补齐，而不是直接放弃。
            let target = match events.last_id() {
                Ok(target) => target,
                Err(error) => {
                    tracing::warn!("event replay failed: {error}");
                    resync(&control, cursor, "replay_failed").await;
                    return;
                }
            };
            loop {
                let batch = match events.since(cursor, target, 500) {
                    Ok(batch) => batch,
                    Err(error) => {
                        tracing::warn!("event replay failed: {error}");
                        resync(&control, cursor, "replay_failed").await;
                        return;
                    }
                };
                if batch.is_empty() {
                    break;
                }
                for event in batch {
                    if wanted(&event, &kinds) && data.send(Frame::Ev(event.clone())).await.is_err()
                    {
                        return;
                    }
                    cursor = event.id;
                }
            }

            loop {
                tokio::select! {
                    _ = stop.cancelled() => return,
                    received = rx.recv() => match received {
                        Ok(event) => {
                            if event.id <= cursor {
                                continue;
                            }
                            cursor = event.id;
                            if wanted(&event, &kinds) && data.send(Frame::Ev(event)).await.is_err() {
                                return;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => break,
                        Err(broadcast::error::RecvError::Closed) => return,
                    },
                }
            }
        }
    });

    ctx.subs.insert(id.clone(), Subscription { task });
    to_value(EventsSubscribeResult {
        subscription_id: id,
    })
}

async fn resync(control: &mpsc::Sender<Frame>, from: i64, reason: &str) {
    let _ = control
        .send(Frame::Resync(Resync {
            reason: reason.to_string(),
            from,
        }))
        .await;
}

fn events_unsubscribe(ctx: &mut ConnCtx, params: Value) -> Result<Value, RpcError> {
    let params: EventsUnsubscribeParams = parse(params)?;
    match ctx.subs.remove(&params.subscription_id) {
        Some(sub) => {
            sub.task.abort();
            Ok(Value::Null)
        }
        None => Err(RpcError::new("not_found", "unknown subscription")),
    }
}

fn wanted(event: &Event, kinds: &Option<Vec<String>>) -> bool {
    match kinds {
        Some(kinds) => kinds.iter().any(|kind| kind == &event.k),
        None => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authorization_matrix() {
        let local = Principal::Local;
        let device = Principal::Device {
            id: "d1".into(),
            revision: 0,
        };
        let ticket = Principal::Ticket {
            device_id: "d1".into(),
            revision: 0,
        };
        let agent = Principal::Agent {
            name: "lead".into(),
        };
        assert!(authorize(&local, PAIRING_CREATE_OFFER).is_ok());
        assert!(authorize(&local, AUTH_LIST_DEVICES).is_ok());

        assert!(authorize(&device, CHAT_SEND).is_ok());
        assert!(authorize(&device, PAIRING_EXCHANGE_TICKET).is_ok());
        assert_eq!(
            authorize(&device, PAIRING_CREATE_OFFER).unwrap_err().code,
            "forbidden"
        );
        assert_eq!(
            authorize(&device, AUTH_LIST_DEVICES).unwrap_err().code,
            "forbidden"
        );

        assert!(authorize(&ticket, PAIRING_EXCHANGE_TICKET).is_ok());
        assert!(authorize(&ticket, AUTH_WHOAMI).is_ok());
        assert!(authorize(&ticket, STATUS_GET).is_ok());
        assert_eq!(authorize(&ticket, CHAT_SEND).unwrap_err().code, "forbidden");
        assert_eq!(
            authorize(&ticket, EVENTS_SUBSCRIBE).unwrap_err().code,
            "forbidden"
        );

        // 主 Bot 的 MCP 令牌只能编排，不能配对、聊天或读设备。
        assert!(authorize(&agent, TASKS_CREATE).is_ok());
        assert!(authorize(&agent, TASKS_PAUSE).is_ok());
        assert!(authorize(&agent, TASKS_DIFF).is_ok());
        assert!(authorize(&agent, TASKS_MERGE).is_ok());
        assert!(authorize(&agent, PROJECTS_ADD).is_ok());
        assert!(authorize(&agent, PROJECTS_CONFIGURE).is_ok());
        assert!(authorize(&agent, SUBTASKS_ACCEPT).is_ok());
        assert!(authorize(&agent, STATUS_GET).is_ok());
        for method in [
            MEMORY_RECALL,
            MEMORY_WRITE,
            MEMORY_LESSONS_ADD,
            MEMORY_LIST,
            MEMORY_FORGET,
            MEMORY_CONSOLIDATE,
        ] {
            assert!(authorize(&agent, method).is_ok(), "{method}");
        }
        for method in [
            PAIRING_CREATE_OFFER,
            AUTH_LIST_DEVICES,
            CHAT_SEND,
            EVENTS_SUBSCRIBE,
            CHAT_HISTORY,
        ] {
            assert_eq!(
                authorize(&agent, method).unwrap_err().code,
                "forbidden",
                "agent should not be allowed to call {method}"
            );
        }
    }

    #[test]
    fn auth_errors_map_to_stable_codes() {
        assert_eq!(auth_code(&AuthError::NotATicket), "not_a_ticket");
        assert_eq!(
            auth_code(&AuthError::TicketAlreadyExchanged),
            "ticket_already_exchanged"
        );
        assert_eq!(
            auth_code(&AuthError::TicketWindowClosed),
            "ticket_window_closed"
        );
        assert_eq!(
            auth_code(&AuthError::DeviceTokenInUse),
            "device_token_in_use"
        );
        assert_eq!(
            auth_code(&AuthError::InvalidDeviceToken),
            "invalid_device_token"
        );
        assert_eq!(auth_code(&AuthError::DeviceNotFound), "device_not_found");
    }
}
