//! 可选 CLI 服务线的产品分发门禁。
//!
//! R2 内测默认可安装审核目录中的服务；公开版必须同时满足：
//! - 强隔离方案已评审通过；
//! - 许可证 / ToS 审核通过；
//! - 应用商店政策（含动态下载代码）预审通过。
//!
//! 服务条目自身必须标记 `public_eligible`。
//!
//! 这些是代码层的硬开关，不能代替实际评审；证据编号和日期用于审计。

use anyhow::{Context, Result, bail};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProductChannel {
    /// R2 内测：只有审核目录，默认关闭；公开分发门禁未过。
    InternalBeta,
    /// 公开版：必须通过全部公开门禁和服务级 `public_eligible`。
    Public,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateCheck {
    pub approved: bool,
    /// 评审记录/工单/报告编号；要能追溯。
    pub evidence: String,
    /// RFC3339 评审时间。
    pub reviewed_at: String,
}

impl GateCheck {
    fn validate(&self, name: &str, now: DateTime<Utc>) -> Result<()> {
        if !self.approved {
            bail!("public release gate {name} is not approved");
        }
        if self.evidence.trim().is_empty() {
            bail!("public release gate {name} has no evidence");
        }
        let reviewed = DateTime::parse_from_rfc3339(&self.reviewed_at)
            .with_context(|| format!("public release gate {name} has an invalid reviewed_at"))?
            .with_timezone(&Utc);
        if reviewed > now {
            bail!("public release gate {name} reviewed_at is in the future");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicReleaseGate {
    pub strong_isolation: GateCheck,
    pub license_terms: GateCheck,
    pub store_policy: GateCheck,
}

impl PublicReleaseGate {
    pub fn validate(&self) -> Result<()> {
        self.validate_at(Utc::now())
    }

    pub fn validate_at(&self, now: DateTime<Utc>) -> Result<()> {
        self.strong_isolation.validate("strong_isolation", now)?;
        self.license_terms.validate("license_terms", now)?;
        self.store_policy.validate("store_policy", now)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approved(name: &str) -> GateCheck {
        GateCheck {
            approved: true,
            evidence: format!("{name}-evidence"),
            reviewed_at: "2026-12-01T00:00:00Z".into(),
        }
    }

    fn gate() -> PublicReleaseGate {
        PublicReleaseGate {
            strong_isolation: approved("isolation"),
            license_terms: approved("license"),
            store_policy: approved("store"),
        }
    }

    #[test]
    fn public_gate_requires_all_three_checks() {
        let gate = gate();
        gate.validate().unwrap();

        let mut gate = self::gate();
        gate.store_policy.approved = false;
        assert!(gate.validate().is_err());

        let mut gate = self::gate();
        gate.license_terms.evidence.clear();
        assert!(gate.validate().is_err());

        let mut gate = self::gate();
        gate.strong_isolation.reviewed_at = "2030-01-01T00:00:00Z".into();
        assert!(gate.validate().is_err());
    }
}
