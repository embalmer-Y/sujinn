//! sujinn 引擎的领域模型。
//!
//! R0 先落模板 registry 和固定工具 allowlist 的任务协议；RPC/Lead/Task 等
//! 后续从旧的 `sujinn-server` 迁入。

pub mod budget;
pub mod template;
pub mod tools;
pub mod web;

pub use budget::{AttemptLease, BudgetStop, TaskBudget};
pub use template::{
    AcceptanceSpec, BudgetSpec, InputSlot, InputSlotKind, Template, TemplateRegistry, TemplateStep,
    UiCopy,
};
pub use tools::{
    ApprovalPolicy, PYTHON_TOOL_IDS, TOOL_SPECS, ToolError, ToolLimits, ToolSpec, Toolbox,
};
pub use web::{WebConfig, WebTools};
