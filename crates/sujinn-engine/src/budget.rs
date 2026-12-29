//! 任务级模型预算与尝试租约。
//!
//! 引擎不直接持有账户/订阅，也不持有长期厂商 API Key：每次开始一次
//! worker 尝试时，从 [TaskBudget] 取剩余预算，交给 App 的 token proxy 去
//! 申请短期任务令牌；尝试结束后按网关用量结算。预算耗尽或重试上限到达时，
//! 引擎不得再为新调用签发 token，也不得再启动尝试。
//!
//! 任务令牌在云/本地网关侧按调用检查预算（见 `sujinn-gateway`）。为 C 臂
//! 轮换 token 时，旧 lease 的 token 应撤销，新 lease 只拿剩余预算；否则
//! 旧 token 的额度和新 token 的额度会叠加成任务预算之外的额外花费。

use std::fmt;

use anyhow::{Result, bail};

use crate::BudgetSpec;

/// 一次尚未结算的 worker 尝试应申请的令牌预算。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttemptLease {
    pub attempt: u32,
    /// 本次短期令牌的预算上限，等于任务剩余预算。
    pub token_budget_micros: u64,
}

/// 引擎拒绝开始新尝试的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetStop {
    BudgetExhausted,
    AttemptsExhausted,
}

impl fmt::Display for BudgetStop {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BudgetStop::BudgetExhausted => formatter.write_str("task model budget exhausted"),
            BudgetStop::AttemptsExhausted => formatter.write_str("task attempt budget exhausted"),
        }
    }
}

impl std::error::Error for BudgetStop {}

/// 一个任务的模型预算账。只记录模型调用的现金成本（micros）；工具、记忆
/// 构建、人工和设备成本由其他 scope 单列，不能混入这个数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskBudget {
    budget_micros: u64,
    spent_micros: u64,
    max_attempts: u32,
    attempts_started: u32,
}

impl TaskBudget {
    pub fn new(budget_micros: u64, max_attempts: u32) -> Result<Self> {
        if budget_micros == 0 {
            bail!("task budget must be greater than zero");
        }
        if max_attempts == 0 {
            bail!("task max_attempts must be greater than zero");
        }
        Ok(Self {
            budget_micros,
            spent_micros: 0,
            max_attempts,
            attempts_started: 0,
        })
    }

    /// 从模板预算构造；模板未校准成本预算时返回 None。
    pub fn from_spec(spec: &BudgetSpec) -> Result<Option<Self>> {
        let Some(budget_micros) = spec.cost_micros else {
            return Ok(None);
        };
        Self::new(budget_micros, spec.max_attempts).map(Some)
    }

    pub fn budget_micros(&self) -> u64 {
        self.budget_micros
    }

    pub fn spent_micros(&self) -> u64 {
        self.spent_micros
    }

    pub fn remaining_micros(&self) -> u64 {
        self.budget_micros.saturating_sub(self.spent_micros)
    }

    pub fn attempts_started(&self) -> u32 {
        self.attempts_started
    }

    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// 开始一次新尝试。返回的租约预算为剩余任务预算；调用方必须用这个数
    /// 申请新的短期任务令牌并撤销旧令牌。一次已经开始的调用可能略微超出
    /// 剩余额度，下一次尝试会在结算后看到真实花费并被拒绝。
    pub fn begin_attempt(&mut self) -> std::result::Result<AttemptLease, BudgetStop> {
        if self.attempts_started >= self.max_attempts {
            return Err(BudgetStop::AttemptsExhausted);
        }
        if self.spent_micros >= self.budget_micros {
            return Err(BudgetStop::BudgetExhausted);
        }
        self.attempts_started += 1;
        Ok(AttemptLease {
            attempt: self.attempts_started,
            token_budget_micros: self.remaining_micros(),
        })
    }

    /// 结算一次尝试/调用发生的模型成本；多计不会回退。
    pub fn settle(&mut self, cost_micros: u64) {
        self.spent_micros = self.spent_micros.saturating_add(cost_micros);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_carry_only_remaining_budget_and_rotate_per_attempt() {
        let mut budget = TaskBudget::new(1_000, 4).unwrap();
        let first = budget.begin_attempt().unwrap();
        assert_eq!(first.attempt, 1);
        assert_eq!(first.token_budget_micros, 1_000);
        budget.settle(600);

        let second = budget.begin_attempt().unwrap();
        assert_eq!(second.attempt, 2);
        assert_eq!(second.token_budget_micros, 400);
        budget.settle(400);
        assert_eq!(budget.remaining_micros(), 0);
        assert_eq!(budget.begin_attempt(), Err(BudgetStop::BudgetExhausted));
    }

    #[test]
    fn attempt_limit_and_overshoot_stop_new_attempts() {
        let mut limited = TaskBudget::new(10_000, 2).unwrap();
        assert!(limited.begin_attempt().is_ok());
        limited.settle(0);
        assert!(limited.begin_attempt().is_ok());
        limited.settle(0);
        assert_eq!(limited.begin_attempt(), Err(BudgetStop::AttemptsExhausted));

        let mut overshot = TaskBudget::new(100, 3).unwrap();
        assert!(overshot.begin_attempt().is_ok());
        overshot.settle(150);
        assert_eq!(overshot.remaining_micros(), 0);
        assert_eq!(overshot.begin_attempt(), Err(BudgetStop::BudgetExhausted));
    }

    #[test]
    fn from_spec_requires_an_explicit_cost_budget() {
        let mut spec = BudgetSpec {
            cost_micros: None,
            ..BudgetSpec::default()
        };
        assert!(TaskBudget::from_spec(&spec).unwrap().is_none());
        spec.cost_micros = Some(9_200);
        let budget = TaskBudget::from_spec(&spec).unwrap().unwrap();
        assert_eq!(budget.budget_micros(), 9_200);
        assert_eq!(budget.max_attempts(), 2);
        assert!(TaskBudget::new(0, 1).is_err());
        assert!(TaskBudget::new(1, 0).is_err());
    }
}
