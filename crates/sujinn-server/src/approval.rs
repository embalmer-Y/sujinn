//! 审批的运行时管理：插入 + 事件、等待权限请求的答复、超时过期。
//!
//! 计划/子任务审批的状态效果由编排器处理；这里只负责记录和通知。

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::json;
use sujinn_core::approvals;
use sujinn_core::{CoreError, Db, EventLog, Result};
use sujinn_proto::methods::{Approval, KIND_APPROVAL_CREATED, KIND_APPROVAL_RESOLVED};

use crate::lead::Lead;

pub struct Approvals {
    db: Arc<Db>,
    events: Arc<EventLog>,
    lead: Mutex<Option<Arc<Lead>>>,
}

impl Approvals {
    pub fn new(db: Arc<Db>, events: Arc<EventLog>) -> Self {
        Self {
            db,
            events,
            lead: Mutex::new(None),
        }
    }

    /// 主 Bot 创建后再挂上；之后的审批会通过 `[系统事件]` 通知它。
    pub fn attach_lead(&self, lead: Arc<Lead>) {
        *self.lead.lock().unwrap_or_else(|error| error.into_inner()) = Some(lead);
    }

    pub fn create(
        &self,
        kind: &str,
        title: &str,
        detail: Option<&str>,
        task_id: Option<&str>,
        subtask_id: Option<&str>,
        payload: &serde_json::Value,
    ) -> Result<Approval> {
        let approval = self.events.transact(|tx| {
            let approval =
                approvals::insert_in(tx.conn(), kind, title, detail, task_id, subtask_id, payload)?;
            tx.append(KIND_APPROVAL_CREATED, json!({ "approval": approval }))?;
            Ok(approval)
        })?;
        self.announce(&approval);
        Ok(approval)
    }

    /// 通知主 Bot 有新的审批。事务内创建的审批由调用方提交后再调用。
    pub fn announce(&self, approval: &Approval) {
        let lead = self
            .lead
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone();
        if let Some(lead) = lead {
            let detail = approval
                .detail
                .as_deref()
                .filter(|detail| !detail.trim().is_empty())
                .map(|detail| format!("\n详情：{detail}"))
                .unwrap_or_default();
            lead.notify(format!(
                "[系统事件] 有新的审批等待用户决定：{}（审批 id: {}，类型: {}）。{detail}\n请把要决定的事简洁地告诉用户，等用户明确同意或拒绝后再调用 approval_resolve；不要替用户决定。用户也可以用任务卡或命令行处理。",
                approval.title, approval.id, approval.kind
            ));
        }
    }

    pub fn list(
        &self,
        status: Option<&str>,
        task_id: Option<&str>,
        limit: u32,
    ) -> Result<Vec<Approval>> {
        approvals::list(&self.db, status, task_id, limit)
    }

    /// 记录用户的决定并广播 `approval.resolved`。已经处理过的审批会报错。
    pub fn resolve(
        &self,
        id: &str,
        approved: bool,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<Approval> {
        let approval = self.events.transact(|tx| {
            let approval = approvals::resolve_in(tx.conn(), id, approved, actor, reason)?;
            tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
            Ok(approval)
        })?;
        if let Err(error) = sujinn_core::audit(&self.db, actor, "approvals.resolve", Some(id)) {
            tracing::warn!("audit write failed: {error}");
        }
        Ok(approval)
    }

    /// 过期一个待处理的审批并广播事件。
    pub fn expire(&self, id: &str, reason: &str) -> Result<Option<Approval>> {
        let expired = self.events.transact(|tx| {
            let Some(approval) = approvals::expire_in(tx.conn(), id, reason)? else {
                return Ok(None);
            };
            tx.append(KIND_APPROVAL_RESOLVED, json!({ "approval": approval }))?;
            Ok(Some(approval))
        })?;
        Ok(expired)
    }

    /// 等用户决定；超时后把审批标成 expired。
    pub async fn wait(&self, id: &str, timeout_secs: u64) -> Result<Approval> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
        loop {
            let Some(approval) = approvals::fetch(&self.db, id)? else {
                return Err(CoreError::NotFound(format!("no approval {id}")));
            };
            if approval.status != "pending" {
                return Ok(approval);
            }
            if tokio::time::Instant::now() >= deadline {
                if let Some(expired) = self.expire(id, "timed out waiting for the user")? {
                    return Ok(expired);
                }
                continue;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    /// 服务启动时：上次进程留下的权限审批已经没人等了，标成过期。
    pub fn expire_stale_permissions(&self) -> Result<usize> {
        let pending = self.list(Some("pending"), None, 500)?;
        let mut count = 0;
        for approval in pending
            .into_iter()
            .filter(|approval| approval.kind == "permission")
        {
            if self
                .expire(&approval.id, "the server restarted before a decision")?
                .is_some()
            {
                count += 1;
            }
        }
        Ok(count)
    }
}
