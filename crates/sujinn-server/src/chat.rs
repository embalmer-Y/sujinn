//! 聊天方法。
//!
//! `chat.send` 把用户消息落库后立即返回，主 Bot 的回复通过 `lead.*` 事件推送。
//! 消息、事件和幂等键在同一个事务里提交，客户端不会看到半截状态。

use std::sync::Arc;

use serde_json::{Value, json};
use sujinn_core::idem;
use sujinn_proto::{RpcError, methods::*};

use crate::rpc::{internal, parse, to_value};
use crate::state::AppState;

const MAX_TEXT_CHARS: usize = 32_000;

pub fn send(
    state: &Arc<AppState>,
    params: Value,
    idem_key: Option<String>,
) -> Result<Value, RpcError> {
    let params: ChatSendParams = parse(params)?;
    let text = params.text.trim();
    if text.is_empty() {
        return Err(RpcError::new("invalid_params", "text is empty"));
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Err(RpcError::new("invalid_params", "text is too long"));
    }
    if let Some(key) = &idem_key {
        if key.len() > idem::MAX_KEY_LEN {
            return Err(RpcError::new("invalid_params", "idem key is too long"));
        }
        if let Some(cached) = idem::get(&state.db, key).map_err(internal)? {
            return Ok(cached);
        }
    }

    let (result, text) = state
        .events
        .transact(|tx| {
            let user = sujinn_core::messages::add_in(tx.conn(), "user", text)?;
            tx.append(KIND_CHAT_USER_MESSAGE, json!({ "message": user }))?;
            let result = serde_json::to_value(ChatSendResult {
                message_id: user.id,
                reply: None,
            })
            .map_err(sujinn_core::CoreError::from)?;
            if let Some(key) = &idem_key {
                idem::put(tx.conn(), key, &result)?;
            }
            Ok((result, text.to_string()))
        })
        .map_err(internal)?;
    // 提交之后再交给主 Bot：它可能在消息事件之前就开始这一轮。
    state.lead.submit(text);
    Ok(result)
}

pub fn history(state: &Arc<AppState>, params: Value) -> Result<Value, RpcError> {
    let params: ChatHistoryParams = parse(params)?;
    let messages =
        sujinn_core::messages::list(&state.db, params.before, params.limit.unwrap_or(50))
            .map_err(internal)?;
    to_value(ChatHistoryResult { messages })
}
