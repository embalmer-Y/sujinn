//! 方法名、参数、返回值和事件种类。
//!
//! 命名空间沿用 Orca 的风格：`status.get`、`chat.send`、`events.subscribe`。

use serde::{Deserialize, Serialize};

pub const STATUS_GET: &str = "status.get";
pub const CHAT_SEND: &str = "chat.send";
pub const CHAT_HISTORY: &str = "chat.history";
pub const EVENTS_SUBSCRIBE: &str = "events.subscribe";
pub const EVENTS_UNSUBSCRIBE: &str = "events.unsubscribe";
pub const PAIRING_CREATE_OFFER: &str = "pairing.createOffer";
pub const PAIRING_EXCHANGE_TICKET: &str = "pairing.exchangeTicket";
pub const AUTH_WHOAMI: &str = "auth.whoami";
pub const AUTH_LIST_DEVICES: &str = "auth.listDevices";
pub const AUTH_REVOKE_DEVICE: &str = "auth.revokeDevice";
pub const SETTINGS_GET: &str = "settings.get";
pub const SETTINGS_SET: &str = "settings.set";
pub const SECRETS_STATUS: &str = "secrets.status";
pub const BACKENDS_STATUS: &str = "backends.status";
pub const AUDIT_LIST: &str = "audit.list";
pub const APPROVALS_LIST: &str = "approvals.list";
pub const APPROVALS_RESOLVE: &str = "approvals.resolve";

pub const KIND_CHAT_USER_MESSAGE: &str = "chat.user_message";
pub const KIND_CHAT_LEAD_MESSAGE: &str = "chat.lead_message";
pub const KIND_NOTICE: &str = "notice";
pub const KIND_AUTH_PAIRED: &str = "auth.paired";
pub const KIND_AUTH_REVOKED: &str = "auth.revoked";
/// 主 Bot 开始处理一条用户消息。
pub const KIND_LEAD_TURN_START: &str = "lead.turn_start";
/// 主 Bot 的一段文本（流式）。
pub const KIND_LEAD_TEXT: &str = "lead.text";
/// 主 Bot 的思考片段。
pub const KIND_LEAD_THINKING: &str = "lead.thinking";
pub const KIND_LEAD_TOOL_CALL: &str = "lead.tool_call";
pub const KIND_LEAD_TOOL_RESULT: &str = "lead.tool_result";
/// 一轮结束。`ok` 为 false 时 `error` 说明原因。
pub const KIND_LEAD_TURN_END: &str = "lead.turn_end";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: i64,
    pub ts: i64,
    /// `user`、`lead` 或 `system`。
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendStatus {
    pub id: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusGetResult {
    pub version: String,
    pub protocol: u32,
    pub home: String,
    pub uptime_secs: u64,
    /// 主 Bot 的状态。M0 是 `stub`，M1 接入 DSH 后换成会话信息。
    pub lead: String,
    pub backends: Vec<BackendStatus>,
    pub last_event_id: i64,
    pub messages: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSendParams {
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatSendResult {
    pub message_id: i64,
    /// M0 的 stub 直接返回回复；M1 起回复通过事件流推送，这里可能为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatHistoryParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatHistoryResult {
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventsSubscribeParams {
    /// 客户端已经收到的最后一条事件序号；服务端补发它之后的事件。省略则只收新事件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    /// 只订阅这些事件种类；省略则全部。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kinds: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventsSubscribeResult {
    pub subscription_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EventsUnsubscribeParams {
    pub subscription_id: String,
}

/// 一个设备。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingCreateOfferParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 票据有效期，秒。默认 600，限制在 60 到 3600。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingCreateOfferResult {
    pub offer_id: String,
    pub ticket: String,
    /// `sujinn://pair?endpoint=<ws-url>&ticket=<ticket>`，发给命令行或手机。
    pub pairing_url: String,
    /// 浏览器入口，配对信息在 URL fragment 里，不进日志。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    pub expires_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingExchangeTicketParams {
    pub ticket: String,
    /// 客户端自己生成的设备令牌，48 到 128 个小写十六进制字符。
    pub device_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairingExchangeTicketResult {
    pub device_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthWhoamiResult {
    /// `local`、`device` 或 `ticket`。
    pub principal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthListDevicesResult {
    pub devices: Vec<DeviceRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthRevokeDeviceParams {
    pub device_id: String,
}

// ── M2：Bot、任务与子任务 ──────────────────────────────────────────────

pub const BOTS_LIST: &str = "bots.list";
pub const BOTS_CREATE: &str = "bots.create";
pub const BOTS_UPDATE: &str = "bots.update";
pub const BOTS_ARCHIVE: &str = "bots.archive";
pub const TASKS_CREATE: &str = "tasks.create";
pub const TASKS_GET: &str = "tasks.get";
pub const TASKS_LIST: &str = "tasks.list";
pub const TASKS_UPDATE_PLAN: &str = "tasks.updatePlan";
pub const TASKS_PAUSE: &str = "tasks.pause";
pub const TASKS_RESUME: &str = "tasks.resume";
pub const TASKS_CANCEL: &str = "tasks.cancel";
pub const TASKS_DIFF: &str = "tasks.diff";
pub const TASKS_MERGE: &str = "tasks.merge";
pub const PROJECTS_LIST: &str = "projects.list";
pub const PROJECTS_ADD: &str = "projects.add";
pub const PROJECTS_CONFIGURE: &str = "projects.configure";
pub const SUBTASKS_GET: &str = "subtasks.get";
pub const SUBTASKS_ACCEPT: &str = "subtasks.accept";
pub const SUBTASKS_RETRY: &str = "subtasks.retry";
pub const SUBTASKS_SEND: &str = "subtasks.send";

pub const KIND_BOT_CREATED: &str = "bot.created";
pub const KIND_BOT_UPDATED: &str = "bot.updated";
pub const KIND_TASK_CREATED: &str = "task.created";
pub const KIND_TASK_UPDATED: &str = "task.updated";
pub const KIND_SUBTASK_UPDATED: &str = "subtask.updated";
pub const KIND_WORKER_TEXT: &str = "worker.text";
pub const KIND_WORKER_THINKING: &str = "worker.thinking";
pub const KIND_WORKER_TOOL_CALL: &str = "worker.tool_call";
pub const KIND_WORKER_TOOL_RESULT: &str = "worker.tool_result";
pub const KIND_WORKER_STATUS: &str = "worker.status";
/// 运行中的 worker 被暂停、取消或服务重启打断。
pub const KIND_WORKER_INTERRUPTED: &str = "worker.interrupted";
/// 子任务执行完（等主 Bot 验收）。
pub const KIND_SUBTASK_FINISHED: &str = "subtask.finished";
/// 子任务执行失败。
pub const KIND_SUBTASK_FAILED: &str = "subtask.failed";
/// 任务的全部子任务都验收通过。
pub const KIND_TASK_ALL_DONE: &str = "task.all_done";
pub const KIND_APPROVAL_CREATED: &str = "approval.created";
pub const KIND_APPROVAL_RESOLVED: &str = "approval.resolved";
pub const KIND_SETTINGS_CHANGED: &str = "settings.changed";
pub const KIND_BUDGET_EXCEEDED: &str = "budget.exceeded";
pub const KIND_STALL_WARNING: &str = "stall.warning";

// ── M4：项目、worktree 与合并 ──────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub id: String,
    pub name: String,
    /// 项目根目录（git 项目是仓库根）。
    pub path: String,
    /// `git` 或 `folder`。
    pub kind: String,
    /// git 仓库根（普通文件夹项目没有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<String>,
    /// 任务 worktree 的起点 ref；省略时用创建任务时的当前 HEAD。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    /// 从项目目录软链到 worktree 的、被 gitignore 的相对路径。
    #[serde(default)]
    pub shared_dirs: Vec<String>,
    /// 从项目目录复制到 worktree 的、被 gitignore 的相对文件。
    #[serde(default)]
    pub copy_files: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectAddParams {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectConfigureParams {
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// 空字符串清除 base_ref。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    /// 空数组清除。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared_dirs: Option<Vec<String>>,
    /// 空数组清除。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_files: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectListResult {
    pub projects: Vec<Project>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProjectResult {
    pub project: Project,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffFile {
    pub path: String,
    #[serde(default)]
    pub additions: u64,
    #[serde(default)]
    pub deletions: u64,
    #[serde(default)]
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommitInfo {
    pub hash: String,
    pub author: String,
    pub date: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskDiffResult {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default)]
    pub diff_stat: String,
    #[serde(default)]
    pub files: Vec<DiffFile>,
    #[serde(default)]
    pub commits: Vec<CommitInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskMergeParams {
    pub task_id: String,
    /// `merge`、`keep` 或 `discard`。
    pub action: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskMergeResult {
    pub task: Task,
    pub subtasks: Vec<Subtask>,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub merged: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// 需要用户审批时返回待处理的审批（例如危险动作 merge）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

/// 一个长期存在的 Bot。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// 工作方式、边界、交付物格式。
    pub prompt: String,
    /// Agent CLI 适配器 id，例如 `dsh`。
    pub backend: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// `write` 或 `read-only`。
    pub permission: String,
    /// `active` 或 `archived`。
    pub status: String,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotCreateParams {
    pub name: String,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotUpdateParams {
    pub bot_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotArchiveParams {
    pub bot_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotListResult {
    pub bots: Vec<Bot>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BotResult {
    pub bot: Bot,
}

/// 一个任务：spec 加一组子任务。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Task {
    pub id: String,
    pub title: String,
    pub goal: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity: Option<String>,
    /// `active`、`paused`、`awaiting_merge`、`done`、`failed`、`cancelled` 等。
    pub status: String,
    /// 任务工作区（M4 之前就是项目目录）。
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// git 项目的任务分支和 worktree；普通文件夹项目为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_commit: Option<String>,
    /// base_ref 是本地分支时的分支名；合并需要它。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_branch: Option<String>,
    /// 合并成功的时间；保留分支但没合并时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_at: Option<i64>,
    /// 最近一次合并失败（例如冲突）的说明。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_error: Option<String>,
    /// 合并后的分支在清理时被删除的时间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_deleted_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subtask {
    pub id: String,
    pub task_id: String,
    /// 在任务里的顺序（从 0 开始）。
    pub idx: i64,
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub bot_id: String,
    /// `write` 或 `read`。
    pub kind: String,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// `pending`、`ready`、`running`、`awaiting_review`、`done`、`failed`、`interrupted`、`cancelled`。
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// 主 Bot 给的返工意见，或者失败自动重试时附上的错误说明；派发时使用一次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// 最近一次 attempt 的错误（失败、中断），用于任务卡和主 Bot 判断。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskSpec {
    pub title: String,
    pub description: String,
    pub acceptance: String,
    pub bot_id: String,
    /// `write` 或 `read`。省略时按 Bot 的权限推断。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// 依赖的同任务子任务下标（必须小于自己的下标）。
    #[serde(default)]
    pub depends_on: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCreateParams {
    pub title: String,
    pub goal: String,
    /// 结构化的任务规格（Goal / Requirements / Acceptance criteria……）。
    pub spec: String,
    /// 任务工作区：一个已存在的绝对路径。
    pub cwd: String,
    /// 可选的项目 id。省略时按 cwd 自动匹配或登记项目。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// 复杂度：`trivial`、`simple`、`moderate` 或 `complex`。系统按它校验团队和子任务规模；
    /// 省略时（旧客户端）只按全局硬上限校验。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity: Option<String>,
    pub subtasks: Vec<SubtaskSpec>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskCreateResult {
    pub task: Task,
    pub subtasks: Vec<Subtask>,
    /// `approval.policy=plan` 时，任务停在 draft，等这个审批通过后才开始。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskGetParams {
    pub task_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskDetail {
    pub task: Task,
    pub subtasks: Vec<Subtask>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskListResult {
    pub tasks: Vec<Task>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskIdParams {
    pub task_id: String,
}

/// 重规划：只改提供的部分；给了子任务就替换所有未完成的子任务（已完成的保留）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TaskUpdatePlanParams {
    pub task_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtasks: Option<Vec<SubtaskSpec>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskAcceptParams {
    pub subtask_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskGetParams {
    pub subtask_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskRetryParams {
    pub subtask_id: String,
    /// 返工意见：会附在这次重试的提示词里。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskSendParams {
    pub subtask_id: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SubtaskResult {
    pub subtask: Subtask,
    /// 验收后任务的当前状态（例如进入 awaiting_merge）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Task>,
}

// ── M5：六层记忆 ──────────────────────────────────────────────────────

pub const MEMORY_RECALL: &str = "memory.recall";
pub const MEMORY_WRITE: &str = "memory.write";
pub const MEMORY_LESSONS_ADD: &str = "memory.lessons.add";
pub const MEMORY_LIST: &str = "memory.list";
pub const MEMORY_FORGET: &str = "memory.forget";
pub const MEMORY_CONSOLIDATE: &str = "memory.consolidate";
/// 某层记忆被写入、替换或遗忘。
pub const KIND_MEMORY_CHANGED: &str = "memory.changed";

/// 一条语义事实（`pref.*`、`project.*`、`user.*`、`lesson.*`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SemanticRecord {
    pub key: String,
    pub value: serde_json::Value,
    pub confidence: f64,
    /// `user_explicit` 或 `consolidation`。
    pub source: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

/// 一条教训：语义表里的 `lesson.*` 行，置信度固定为 1.0。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LessonRecord {
    pub key: String,
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative: Option<String>,
    /// `tool`、`preference` 或 `knowledge`。
    pub category: String,
    pub source: String,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
}

/// 一条情景记忆：过去对话里的一个片段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpisodicRecord {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub importance: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_accessed_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cosine: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryRecallParams {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryRecallResult {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
    #[serde(default)]
    pub semantic: Vec<SemanticRecord>,
    #[serde(default)]
    pub lessons: Vec<LessonRecord>,
    #[serde(default)]
    pub episodic: Vec<EpisodicRecord>,
    /// 供 Agent 注入的完整文本块（已按各层上限截断）。
    pub prompt: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryWriteParams {
    /// 以 `pref.`、`project.`、`user.` 开头的键；`lesson.*` 用 `memory.lessons.add`。
    pub key: String,
    pub value: serde_json::Value,
    /// 0–1；用户明示可以省略（按 1.0 处理）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryWriteResult {
    pub key: String,
    /// `created`、`updated`、`unchanged` 或 `rejected`。
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<SemanticRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryLessonsAddParams {
    pub rule: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative: Option<String>,
    /// `tool`、`preference` 或 `knowledge`；默认 `knowledge`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryLessonResult {
    pub lesson: LessonRecord,
    /// `created`、`updated`、`unchanged` 或 `rejected`。
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryListParams {
    /// `all`（默认）、`semantic`、`lessons`、`episodic`、`preferences`、`projects`、`history`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryStats {
    pub semantic_count: i64,
    pub lesson_count: i64,
    pub episodic_count: i64,
    pub history_days: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_consolidated_at: Option<i64>,
    pub pending_user_messages: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryListResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projects: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<String>,
    #[serde(default)]
    pub semantic: Vec<SemanticRecord>,
    #[serde(default)]
    pub lessons: Vec<LessonRecord>,
    #[serde(default)]
    pub episodic: Vec<EpisodicRecord>,
    pub stats: MemoryStats,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryForgetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// 按文字查找并遗忘：语义键/值、教训规则或情景文本包含这段文字。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryForgetResult {
    /// 被遗忘的条目标识（语义/教训用 key，情景用 id）。
    #[serde(default)]
    pub forgotten: Vec<String>,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryConsolidateParams {
    /// `auto`（默认）、`messages` 或 `idle`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MemoryConsolidateResult {
    pub mode: String,
    pub ran: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default)]
    pub semantic_written: usize,
    #[serde(default)]
    pub episodic_written: usize,
    #[serde(default)]
    pub lessons_written: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_entry: Option<String>,
}

// ── M6：设置、审计、密钥与审批 ────────────────────────────────────────

/// 一项设置。`value` 是生效值；`default` 是代码里的默认值。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingItem {
    pub key: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsGetParams {
    /// 只取这些键；与 `prefix` 可同时给。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<String>>,
    /// 按前缀过滤（例如 `memory.`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsGetResult {
    pub settings: Vec<SettingItem>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetParams {
    pub key: String,
    /// 省略或 null 表示恢复默认（删除数据库里的覆盖值）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsSetResult {
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: i64,
    pub ts: i64,
    pub actor: String,
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuditListResult {
    pub entries: Vec<AuditEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretsStatusParams {
    /// 检查这些名字；省略时列出文件里有记录的密钥。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretStatus {
    pub name: String,
    pub set: bool,
    /// `file`、`env` 或 `none`。不返回密钥值。
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretsStatusResult {
    pub secrets: Vec<SecretStatus>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BackendsStatusResult {
    pub backends: Vec<BackendStatus>,
}

/// 一个待审批的决定。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Approval {
    pub id: String,
    /// `task_plan`、`subtask_step`、`permission` 或 `merge`。
    pub kind: String,
    /// `pending`、`approved`、`rejected`、`expired` 或 `cancelled`。
    pub status: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtask_id: Option<String>,
    /// 审批的具体内容（任务计划、子任务、权限请求或合并参数）。
    #[serde(default)]
    pub payload: serde_json::Value,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
    /// `approved`、`rejected` 或 `expired`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalListParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalListResult {
    pub approvals: Vec<Approval>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalResolveParams {
    pub approval_id: String,
    pub approved: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApprovalResolveResult {
    pub approval: Approval,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<Task>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtask: Option<Subtask>,
}
