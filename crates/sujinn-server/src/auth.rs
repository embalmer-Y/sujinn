//! 服务端认证：本机运行时令牌加设备注册表。
//!
//! 本机连接用运行时令牌（写在权限 600 的 `run/sujinnd.json` 里），身份是 `Local`。
//! 远程连接用设备令牌或配对票据，身份是 `Device` 或 `Ticket`。

use std::sync::Arc;

use sujinn_core::auth::{hash_token, random_hex, token_matches};
use sujinn_core::{AuthStore, Db, Principal};

pub struct ServerAuth {
    store: AuthStore,
    local_token: String,
    local_token_hash: String,
    /// 给主 Bot 的 MCP 服务器的受限令牌：只能调 Bot、任务、子任务方法。
    agent_token: String,
    agent_token_hash: String,
}

impl ServerAuth {
    pub fn new(db: Arc<Db>) -> Self {
        let local_token = random_hex(32);
        let local_token_hash = hash_token(&local_token);
        let agent_token = random_hex(32);
        let agent_token_hash = hash_token(&agent_token);
        Self {
            store: AuthStore::new(db),
            local_token,
            local_token_hash,
            agent_token,
            agent_token_hash,
        }
    }

    pub fn local_token(&self) -> &str {
        &self.local_token
    }

    pub fn agent_token(&self) -> &str {
        &self.agent_token
    }

    pub fn authenticate(&self, token: Option<&str>) -> Option<Principal> {
        let token = token?;
        if token_matches(token, &self.local_token_hash) {
            return Some(Principal::Local);
        }
        if token_matches(token, &self.agent_token_hash) {
            return Some(Principal::Agent {
                name: "lead".to_string(),
            });
        }
        self.store.authenticate(token).ok().flatten()
    }

    /// 每个请求前复查，撤销和换票立即生效。
    pub fn revalidate(&self, principal: &Principal) -> bool {
        match principal {
            Principal::Local | Principal::Agent { .. } => true,
            other => self.store.revalidate(other).unwrap_or(false),
        }
    }

    pub fn store(&self) -> &AuthStore {
        &self.store
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_token_is_separate_and_authenticates_as_agent() {
        let auth = ServerAuth::new(Arc::new(Db::open_in_memory().unwrap()));
        assert_ne!(auth.local_token(), auth.agent_token());
        assert!(matches!(
            auth.authenticate(Some(auth.local_token())),
            Some(Principal::Local)
        ));
        let principal = auth
            .authenticate(Some(auth.agent_token()))
            .expect("the agent token must authenticate");
        assert!(matches!(principal, Principal::Agent { ref name } if name == "lead"));
        assert!(auth.revalidate(&principal));
        assert!(auth.authenticate(Some("nope")).is_none());
    }
}
