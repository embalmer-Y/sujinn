//! sujinn 给主 Bot 用的 MCP 服务器（stdio）。
//!
//! 每个工具只是 sujinnd 的一个 RPC 方法的薄封装，自己不做业务判断：
//! 通过本机 Unix socket 和运行时令牌连到 `sujinnd`（由 `SUJINN_HOME` 决定数据目录）。
//!
//! 主 Bot 的 DSH 会话在 `session/new` 时带上这个服务器，工具名在模型看来是
//! `mcp__sujinn__bot_create` 这样的形式。

use std::sync::Arc;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::model::{ErrorData, ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt, tool, tool_handler, tool_router};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use sujinn_client::Client;
use sujinn_proto::methods::*;
use tokio::sync::Mutex;

#[derive(Clone)]
struct Sujinn {
    client: Arc<Mutex<Option<Client>>>,
}

fn tool_error(message: impl Into<String>) -> ErrorData {
    ErrorData::internal_error(message.into(), None)
}

impl Sujinn {
    /// 调一个 RPC 方法。连接断了会重连一次。
    async fn call(&self, method: &str, params: Value) -> Result<Json<Value>, ErrorData> {
        // 重连后重发同一个请求时要能拿到第一次的结果，所以副作用方法带一个幂等键。
        let idem = idempotent_method(method).then(|| uuid::Uuid::new_v4().to_string());
        let mut guard = self.client.lock().await;
        for attempt in 0..2 {
            if guard.is_none() {
                match Client::connect(None, None).await {
                    Ok(client) => *guard = Some(client),
                    Err(error) => {
                        return Err(tool_error(format!(
                            "cannot connect to sujinnd (is it running? is SUJINN_HOME set?): {error}"
                        )));
                    }
                }
            }
            let client = guard.as_mut().expect("connected just above");
            match client
                .request_with(method, params.clone(), idem.clone())
                .await
            {
                Ok(value) => return Ok(Json(value)),
                // 没有错误码说明是传输层问题：丢连接重连一次。
                Err(error) if error.code().is_none() && attempt == 0 => {
                    *guard = None;
                }
                Err(error) => return Err(tool_error(format!("{method}: {error}"))),
            }
        }
        Err(tool_error(format!("{method}: connection failed")))
    }
}

fn idempotent_method(method: &str) -> bool {
    matches!(
        method,
        BOTS_CREATE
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

// ── 工具参数 ─────────────────────────────────────────────────────────

#[derive(Debug, Deserialize, JsonSchema)]
struct BotCreateInput {
    /// Bot 的名字；必须唯一（例如「后端工程师」「代码审阅」）
    name: String,
    /// 职责，一句话
    role: String,
    /// 补充说明，可选
    #[serde(default)]
    description: Option<String>,
    /// 工作方式、边界、交付物格式——会作为这个 Bot 的系统提示
    prompt: String,
    /// 后端适配器 id，默认 dsh；一般不用填
    #[serde(default)]
    backend: Option<String>,
    /// 模型 id，可选（省略用后端默认）
    #[serde(default)]
    model: Option<String>,
    /// 推理强度，可选（例如 low / high / max）
    #[serde(default)]
    reasoning_effort: Option<String>,
    /// 权限：write 或 read-only，默认 write
    #[serde(default)]
    permission: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct BotUpdateInput {
    bot_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    backend: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    permission: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MemoryRecallInput {
    /// 要回忆的主题或问题
    query: String,
    /// 每层最多返回多少条，可选
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MemoryWriteInput {
    /// 键：以 pref.、project. 或 user. 开头，只能用小写字母、数字、点和下划线
    key: String,
    /// 值：字符串、数字或布尔值（不要对象或数组）
    value: Value,
    /// 置信度 0–1，可选；用户明示时按 1.0 处理
    #[serde(default)]
    confidence: Option<f64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MemoryLessonsAddInput {
    /// 规则：以后要遵守的做法
    rule: String,
    /// 反例或不该做的事，可选
    #[serde(default)]
    negative: Option<String>,
    /// 分类：tool、preference 或 knowledge，默认 knowledge
    #[serde(default)]
    category: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MemoryListInput {
    /// all、semantic、lessons、episodic、preferences、projects 或 history
    #[serde(default)]
    kind: Option<String>,
    /// 每类最多返回多少条，可选
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct MemoryForgetInput {
    /// 要遗忘的语义键或教训键，可选
    #[serde(default)]
    key: Option<String>,
    /// 要遗忘的情景 id，可选
    #[serde(default)]
    id: Option<String>,
    /// 按文字查找并遗忘（语义键/值、教训规则或情景文本包含这段文字），可选
    #[serde(default)]
    query: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SettingsGetInput {
    /// 只取这些键，可选
    #[serde(default)]
    keys: Option<Vec<String>>,
    /// 按前缀过滤，例如 memory.
    #[serde(default)]
    prefix: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SettingsSetInput {
    /// 设置键
    key: String,
    /// 新值；省略或 null 表示恢复默认
    #[serde(default)]
    value: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SecretsStatusInput {
    /// 检查这些密钥名，可选；只返回是否设置，不返回值
    #[serde(default)]
    names: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct AuditListInput {
    /// 按动作过滤，例如 settings.set
    #[serde(default)]
    action: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ApprovalListInput {
    /// pending、approved、rejected、expired 或 cancelled
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    limit: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ApprovalResolveInput {
    /// 审批 id（approval_created 事件或 list 里能查到）
    approval_id: String,
    /// true 批准，false 拒绝
    approved: bool,
    /// 给用户看的原因，可选
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct BotIdInput {
    bot_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SubtaskInput {
    /// 子任务标题
    title: String,
    /// 做什么、怎么做
    description: String,
    /// 怎么算做完（可验证的标准）
    acceptance: String,
    /// 执行这个子任务的 Bot id
    bot_id: String,
    /// write（会改文件）或 read（只读）。省略时按 Bot 权限推断
    #[serde(default)]
    kind: Option<String>,
    /// 依赖的同任务子任务下标（从 0 开始，必须小于自己的下标）
    #[serde(default)]
    depends_on: Vec<usize>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TaskCreateInput {
    /// 任务标题
    title: String,
    /// 目标，一两句话
    goal: String,
    /// 结构化规格：目标、需求、验收标准、约束、风险
    spec: String,
    /// 任务工作区：一个已存在的绝对目录
    cwd: String,
    /// 可选的项目 id；省略时按 cwd 自动匹配或登记项目
    #[serde(default)]
    project_id: Option<String>,
    /// 复杂度：trivial（1 子任务）/ simple（1–2）/ moderate（3–6）/ complex（5–12 子任务），
    /// 系统会按它校验团队和子任务数量
    complexity: String,
    /// 子任务列表。依赖用下标表达；同一目录同一时刻只跑一个 write 子任务
    subtasks: Vec<SubtaskInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TaskUpdatePlanInput {
    task_id: String,
    /// 新的 spec，可选；不传就保留原来的
    #[serde(default)]
    spec: Option<String>,
    /// 新的复杂度，可选；必须同时给新的 subtasks
    #[serde(default)]
    complexity: Option<String>,
    /// 新的子任务列表，可选。给了就替换所有未完成的子任务（已完成的保留）
    #[serde(default)]
    subtasks: Option<Vec<SubtaskInput>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TaskIdInput {
    task_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ProjectAddInput {
    /// 项目目录：git 仓库（会自动取仓库根）或普通文件夹
    path: String,
    /// 项目名称，可选；默认用目录名
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ProjectConfigureInput {
    project_id: String,
    /// 新的名称，可选
    #[serde(default)]
    name: Option<String>,
    /// worktree 的起点 ref（分支、tag 或 commit）；空字符串清除。只有 git 项目支持
    #[serde(default)]
    base_ref: Option<String>,
    /// 从主项目软链到 worktree 的 gitignore 路径；空数组清除
    #[serde(default)]
    shared_dirs: Option<Vec<String>>,
    /// 从主项目复制到 worktree 的 gitignore 文件；空数组清除
    #[serde(default)]
    copy_files: Option<Vec<String>>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TaskMergeInput {
    task_id: String,
    /// merge=合并到 base 分支；keep=保留分支并删除 worktree；discard=丢弃 worktree 和分支
    action: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SubtaskIdInput {
    subtask_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SubtaskRetryInput {
    subtask_id: String,
    /// 返工意见，会附在这次重试的提示词里
    #[serde(default)]
    note: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct SubtaskSendInput {
    subtask_id: String,
    /// 补充给 worker 的具体要求
    message: String,
}

fn to_specs(items: Vec<SubtaskInput>) -> Vec<SubtaskSpec> {
    items
        .into_iter()
        .map(|item| SubtaskSpec {
            title: item.title,
            description: item.description,
            acceptance: item.acceptance,
            bot_id: item.bot_id,
            kind: item.kind,
            depends_on: item.depends_on,
        })
        .collect()
}

// ── 工具 ─────────────────────────────────────────────────────────────

#[tool_router]
impl Sujinn {
    #[tool(
        name = "bot_list",
        description = "列出已有的 Bot（名称、职责、权限、状态、id）。创建任务前先看有没有可复用的 Bot。"
    )]
    async fn bot_list(&self) -> Result<Json<Value>, ErrorData> {
        self.call(BOTS_LIST, Value::Null).await
    }

    #[tool(
        name = "bot_create",
        description = "创建一个长期存在的 Bot。需要名称、职责、提示词（工作方式、边界、交付物格式）、权限（write / read-only）。"
    )]
    async fn bot_create(
        &self,
        Parameters(input): Parameters<BotCreateInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let params = BotCreateParams {
            name: input.name,
            role: input.role,
            description: input.description,
            prompt: input.prompt,
            backend: input.backend,
            model: input.model,
            reasoning_effort: input.reasoning_effort,
            permission: input.permission,
        };
        self.call(
            BOTS_CREATE,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "bot_update",
        description = "修改一个已有 Bot 的字段（只改传入的字段）。"
    )]
    async fn bot_update(
        &self,
        Parameters(input): Parameters<BotUpdateInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let params = BotUpdateParams {
            bot_id: input.bot_id,
            name: input.name,
            role: input.role,
            description: input.description,
            prompt: input.prompt,
            backend: input.backend,
            model: input.model,
            reasoning_effort: input.reasoning_effort,
            permission: input.permission,
        };
        self.call(
            BOTS_UPDATE,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "bot_archive",
        description = "归档一个 Bot：不再用于新任务，但它的记忆仍保留。"
    )]
    async fn bot_archive(
        &self,
        Parameters(input): Parameters<BotIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(BOTS_ARCHIVE, json!({ "bot_id": input.bot_id }))
            .await
    }

    #[tool(
        name = "project_list",
        description = "列出登记过的项目（git 仓库或普通文件夹）、它们的 base_ref、shared_dirs 和 copy_files。"
    )]
    async fn project_list(&self) -> Result<Json<Value>, ErrorData> {
        self.call(PROJECTS_LIST, Value::Null).await
    }

    #[tool(
        name = "project_add",
        description = "登记一个项目。git 仓库会记录仓库根，任务会为它创建 worktree；普通文件夹原地工作。"
    )]
    async fn project_add(
        &self,
        Parameters(input): Parameters<ProjectAddInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let params = ProjectAddParams {
            path: input.path,
            name: input.name,
        };
        self.call(
            PROJECTS_ADD,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "project_configure",
        description = "配置项目：名称、worktree 的起点 base_ref、共享的 shared_dirs（软链）和复制的 copy_files。后两者必须是 gitignore 的相对路径；空数组/空 base_ref 会清除。"
    )]
    async fn project_configure(
        &self,
        Parameters(input): Parameters<ProjectConfigureInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let params = ProjectConfigureParams {
            project_id: input.project_id,
            name: input.name,
            base_ref: input.base_ref,
            shared_dirs: input.shared_dirs,
            copy_files: input.copy_files,
        };
        self.call(
            PROJECTS_CONFIGURE,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "task_create",
        description = "创建一个任务和它的子任务。服务端会按依赖和单写者规则自动派发子任务；git 仓库里的任务会创建隔离 worktree 和分支。子任务执行完会以 [系统事件] 消息通知你，不要轮询。"
    )]
    async fn task_create(
        &self,
        Parameters(input): Parameters<TaskCreateInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let subtasks = to_specs(input.subtasks);
        let params = TaskCreateParams {
            title: input.title,
            goal: input.goal,
            spec: input.spec,
            cwd: input.cwd,
            project_id: input.project_id,
            complexity: Some(input.complexity),
            subtasks,
        };
        self.call(
            TASKS_CREATE,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "task_get",
        description = "查看一个任务和它的所有子任务当前状态、结果。"
    )]
    async fn task_get(
        &self,
        Parameters(input): Parameters<TaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_GET, json!({ "task_id": input.task_id }))
            .await
    }

    #[tool(name = "task_list", description = "列出最近的任务。")]
    async fn task_list(&self) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_LIST, Value::Null).await
    }

    #[tool(
        name = "task_update_plan",
        description = "重规划一个任务：可以只更新 spec，或给出新的子任务列表。已完成的子任务保留，其余未完成的会被替换；有子任务正在运行或 worker 还没停稳时会被拒绝（先 task_pause 等它们停下）。"
    )]
    async fn task_update_plan(
        &self,
        Parameters(input): Parameters<TaskUpdatePlanInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let mut params = serde_json::Map::new();
        params.insert("task_id".into(), Value::String(input.task_id));
        if let Some(spec) = input.spec {
            params.insert("spec".into(), Value::String(spec));
        }
        if let Some(complexity) = input.complexity {
            params.insert("complexity".into(), Value::String(complexity));
        }
        if let Some(subtasks) = input.subtasks {
            params.insert(
                "subtasks".into(),
                serde_json::to_value(to_specs(subtasks)).map_err(|e| tool_error(e.to_string()))?,
            );
        }
        self.call(TASKS_UPDATE_PLAN, Value::Object(params)).await
    }

    #[tool(
        name = "task_pause",
        description = "暂停任务：停止派发，运行中的 worker 会被取消并标记为 interrupted。"
    )]
    async fn task_pause(
        &self,
        Parameters(input): Parameters<TaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_PAUSE, json!({ "task_id": input.task_id }))
            .await
    }

    #[tool(
        name = "task_resume",
        description = "恢复暂停的任务，或重试 active 任务里被中断的子任务：中断的子任务会自动重试一次并续接原会话。"
    )]
    async fn task_resume(
        &self,
        Parameters(input): Parameters<TaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_RESUME, json!({ "task_id": input.task_id }))
            .await
    }

    #[tool(
        name = "task_cancel",
        description = "取消任务：停止派发，取消运行中的 worker，未完成的子任务标记为 cancelled。已取消的任务不能再重试或重规划。"
    )]
    async fn task_cancel(
        &self,
        Parameters(input): Parameters<TaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_CANCEL, json!({ "task_id": input.task_id }))
            .await
    }

    #[tool(
        name = "task_diff",
        description = "查看 git 任务分支相对 base 的改动（diff_stat、文件增删行数、提交列表）。会先把 worktree 中的改动提交到任务分支。"
    )]
    async fn task_diff(
        &self,
        Parameters(input): Parameters<TaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(TASKS_DIFF, json!({ "task_id": input.task_id }))
            .await
    }

    #[tool(
        name = "task_merge",
        description = "处理一个等待合并的 git 任务：action=merge 合并到 base 分支（主检出必须干净且在该分支）；keep 保留分支并删除 worktree；discard 丢弃 worktree 和分支。先用 task_diff 给用户看改动并让用户选择，不要替用户决定。冲突时任务会被暂停。"
    )]
    async fn task_merge(
        &self,
        Parameters(input): Parameters<TaskMergeInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let params = TaskMergeParams {
            task_id: input.task_id,
            action: input.action,
        };
        self.call(
            TASKS_MERGE,
            serde_json::to_value(params).map_err(|e| tool_error(e.to_string()))?,
        )
        .await
    }

    #[tool(
        name = "subtask_get",
        description = "查看一个子任务的当前状态、结果和最近一次错误。"
    )]
    async fn subtask_get(
        &self,
        Parameters(input): Parameters<SubtaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(SUBTASKS_GET, json!({ "subtask_id": input.subtask_id }))
            .await
    }

    #[tool(
        name = "subtask_accept",
        description = "验收通过一个处于 awaiting_review 的子任务。所有子任务都通过后：普通文件夹任务直接完成；git 任务进入 awaiting_merge（先 task_diff 再让用户选择 task_merge 的动作）。"
    )]
    async fn subtask_accept(
        &self,
        Parameters(input): Parameters<SubtaskIdInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(SUBTASKS_ACCEPT, json!({ "subtask_id": input.subtask_id }))
            .await
    }

    #[tool(
        name = "subtask_retry",
        description = "让一个已完成/失败/待验收/被中断的子任务重做（续接同一会话）。请写明返工或重试说明。"
    )]
    async fn subtask_retry(
        &self,
        Parameters(input): Parameters<SubtaskRetryInput>,
    ) -> Result<Json<Value>, ErrorData> {
        let mut params = json!({ "subtask_id": input.subtask_id });
        if let Some(note) = input.note {
            params["note"] = Value::String(note);
        }
        self.call(SUBTASKS_RETRY, params).await
    }

    #[tool(
        name = "subtask_send",
        description = "给子任务补充具体要求并让它重做（续接同一会话）。"
    )]
    async fn subtask_send(
        &self,
        Parameters(input): Parameters<SubtaskSendInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            SUBTASKS_SEND,
            json!({ "subtask_id": input.subtask_id, "message": input.message }),
        )
        .await
    }

    #[tool(
        name = "memory_recall",
        description = "按主题检索长期记忆，返回偏好、项目、近期历史、语义事实、教训和情景片段，以及可直接引用的注入文本。"
    )]
    async fn memory_recall(
        &self,
        Parameters(input): Parameters<MemoryRecallInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            MEMORY_RECALL,
            json!({ "query": input.query, "limit": input.limit }),
        )
        .await
    }

    #[tool(
        name = "memory_write",
        description = "写入一条长期语义事实（key 以 pref.、project. 或 user. 开头）。只在用户明确说「记住 X」或明确确认某条事实时调用。"
    )]
    async fn memory_write(
        &self,
        Parameters(input): Parameters<MemoryWriteInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            MEMORY_WRITE,
            json!({ "key": input.key, "value": input.value, "confidence": input.confidence }),
        )
        .await
    }

    #[tool(
        name = "memory_lessons_add",
        description = "添加一条教训（用户明确教给你的规则，例如「以后都 Y」「不要 Z」）。只在用户明确要求记住时调用；不要从你自己的推断写入。"
    )]
    async fn memory_lessons_add(
        &self,
        Parameters(input): Parameters<MemoryLessonsAddInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            MEMORY_LESSONS_ADD,
            json!({
                "rule": input.rule,
                "negative": input.negative,
                "category": input.category,
            }),
        )
        .await
    }

    #[tool(
        name = "memory_list",
        description = "列出长期记忆（可按 all、semantic、lessons、episodic、preferences、projects、history 过滤），并返回各层统计。"
    )]
    async fn memory_list(
        &self,
        Parameters(input): Parameters<MemoryListInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            MEMORY_LIST,
            json!({ "kind": input.kind, "limit": input.limit }),
        )
        .await
    }

    #[tool(
        name = "memory_forget",
        description = "遗忘记忆：按 key（语义/教训键）、id（情景 id）或 query（文字匹配）删除。用户明确说「忘掉 X」时使用。"
    )]
    async fn memory_forget(
        &self,
        Parameters(input): Parameters<MemoryForgetInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            MEMORY_FORGET,
            json!({ "key": input.key, "id": input.id, "query": input.query }),
        )
        .await
    }

    #[tool(
        name = "settings_get",
        description = "查看设置（生效值和默认值），可按键或前缀过滤。"
    )]
    async fn settings_get(
        &self,
        Parameters(input): Parameters<SettingsGetInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            SETTINGS_GET,
            json!({ "keys": input.keys, "prefix": input.prefix }),
        )
        .await
    }

    #[tool(
        name = "settings_set",
        description = "修改一个设置；省略 value 表示恢复默认。修改会写审计并广播 settings.changed。只在用户明确要求时调用。"
    )]
    async fn settings_set(
        &self,
        Parameters(input): Parameters<SettingsSetInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            SETTINGS_SET,
            json!({ "key": input.key, "value": input.value }),
        )
        .await
    }

    #[tool(
        name = "secrets_status",
        description = "查看密钥是否已设置（只返回名字、是否设置和来源，不返回密钥值）。"
    )]
    async fn secrets_status(
        &self,
        Parameters(input): Parameters<SecretsStatusInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(SECRETS_STATUS, json!({ "names": input.names }))
            .await
    }

    #[tool(
        name = "backends_status",
        description = "检查各 Agent 后端（dsh、stub）是否可用。"
    )]
    async fn backends_status(&self) -> Result<Json<Value>, ErrorData> {
        self.call(BACKENDS_STATUS, Value::Null).await
    }

    #[tool(
        name = "audit_list",
        description = "查看最近的审计记录（谁在什么时候做了什么），可按动作过滤。"
    )]
    async fn audit_list(
        &self,
        Parameters(input): Parameters<AuditListInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            AUDIT_LIST,
            json!({ "action": input.action, "limit": input.limit }),
        )
        .await
    }

    #[tool(
        name = "approval_list",
        description = "列出审批（待处理的、或按任务过滤）。用户批准/拒绝前先用它确认审批 id。"
    )]
    async fn approval_list(
        &self,
        Parameters(input): Parameters<ApprovalListInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            APPROVALS_LIST,
            json!({ "status": input.status, "task_id": input.task_id, "limit": input.limit }),
        )
        .await
    }

    #[tool(
        name = "approval_resolve",
        description = "记录用户对审批的决定（approval_id、approved）。必须等用户在聊天里明确同意或拒绝后再调用；不要替用户决定。"
    )]
    async fn approval_resolve(
        &self,
        Parameters(input): Parameters<ApprovalResolveInput>,
    ) -> Result<Json<Value>, ErrorData> {
        self.call(
            APPROVALS_RESOLVE,
            json!({
                "approval_id": input.approval_id,
                "approved": input.approved,
                "reason": input.reason,
            }),
        )
        .await
    }
}

#[tool_handler]
impl ServerHandler for Sujinn {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions("sujinn 的编排工具：管理 Bot、任务与子任务、长期记忆、设置与审批。方法是异步的，子任务完成后会以 [系统事件] 消息通知你。")
            .with_server_info(rmcp::model::Implementation::new(
                "sujinn-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let server = Sujinn {
        client: Arc::new(Mutex::new(None)),
    };
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_match_the_contract() {
        let router = Sujinn::tool_router();
        let names: Vec<String> = router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.to_string())
            .collect();
        for expected in [
            "bot_list",
            "bot_create",
            "bot_update",
            "bot_archive",
            "project_list",
            "project_add",
            "project_configure",
            "task_create",
            "task_get",
            "task_list",
            "task_update_plan",
            "task_pause",
            "task_resume",
            "task_cancel",
            "task_diff",
            "task_merge",
            "subtask_get",
            "subtask_accept",
            "subtask_retry",
            "subtask_send",
            "memory_recall",
            "memory_write",
            "memory_lessons_add",
            "memory_list",
            "memory_forget",
            "settings_get",
            "settings_set",
            "secrets_status",
            "backends_status",
            "audit_list",
            "approval_list",
            "approval_resolve",
        ] {
            assert!(
                names.iter().any(|name| name == expected),
                "missing tool {expected}: {names:?}"
            );
        }
    }

    #[test]
    fn task_create_schema_has_required_fields() {
        let router = Sujinn::tool_router();
        let tool = router.get("task_create").expect("task_create exists");
        let json = serde_json::to_value(&tool.input_schema).unwrap();
        let required = json["required"].as_array().unwrap();
        let required: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
        for field in ["title", "goal", "spec", "cwd", "complexity", "subtasks"] {
            assert!(
                required.contains(&field),
                "missing required {field}: {json}"
            );
        }
    }
}
