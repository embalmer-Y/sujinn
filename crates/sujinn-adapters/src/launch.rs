//! DSH 每次启动的 Cordis patch。
//!
//! Ported from Orca <https://github.com/stablyai/orca> @3a11e2cb1f1a93c840f6ea8a9cb21d1fe9753d7c,
//! `src/main/dsh/dsh-acp-launch-spec.ts` (`deliverDshInstructions`) and the launch patch in
//! `src/main/acp/launch/*`.
//!
//! Copyright (c) 2026 Lovecast Inc. Licensed under the MIT License; see `licenses/orca-LICENSE.txt`.
//!
//! Changes: translated to Rust; only the read-only / workspace-write modes are produced
//! (no full access); the launch directory is removed when the worker finishes.
//!
//! 为什么需要 patch：DSH 的 ACP 服务器不公布 `sessionCapabilities.systemPrompt`，
//! 也不能通过协议设置沙箱和审批策略。所以每次启动写一个只属于这次执行的插件，
//! 用它注入系统提示、沙箱模式和审批策略，并禁用 DSH 自带的 permission 插件
//! （切换权限只能由 sujinn 决定）。不改用户的 DSH profile。

use std::path::{Path, PathBuf};

use crate::Permission;

/// 设计里的自定义模型网关路由。通过 DSH 的 pi-ai provider row 注入；
/// Key 不写进 patch，而是引用一个环境变量。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DshProviderConfig {
    /// provider route id，例如 `sujinn-gateway`。
    pub provider: String,
    pub base_url: String,
    pub model: String,
    /// 由 DSH 进程环境提供的 API key 变量名。
    pub api_key_env: String,
    pub display_name: Option<String>,
}

/// 一次启动的 patch 文件。
pub struct DshLaunch {
    dir: PathBuf,
    patch: PathBuf,
}

impl DshLaunch {
    /// `--patch` 及参数。
    pub fn args(&self) -> Vec<String> {
        vec!["--patch".to_string(), self.patch.display().to_string()]
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn patch_path(&self) -> &Path {
        &self.patch
    }

    /// 删除这次启动的临时文件。进程启动后 patch 已被读取，可以随时删。
    pub fn cleanup(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// 在 `base_dir/<id>/` 下写插件和 patch 文件。
///
/// `id` 必须是一个不含路径分隔符的名字（调用方用 attempt id）。
pub fn prepare_launch(
    base_dir: &Path,
    id: &str,
    system_prompt: &str,
    permission: Permission,
) -> std::io::Result<DshLaunch> {
    prepare_launch_with_provider(base_dir, id, system_prompt, permission, None)
}

/// 像 [prepare_launch] 一样写 patch，并可选择注入一个自定义 provider 和默认模型。
pub fn prepare_launch_with_provider(
    base_dir: &Path,
    id: &str,
    system_prompt: &str,
    permission: Permission,
    provider: Option<&DshProviderConfig>,
) -> std::io::Result<DshLaunch> {
    prepare_launch_full(base_dir, id, system_prompt, permission, provider, false)
}

/// 完整启动选项；`disable_native_tools` 用于把 DSH 的工具面裁剪为只保留
/// MCP/固定工具（v2 Worker 使用）。旧 v1 流程默认保持原生工具。
pub fn prepare_launch_full(
    base_dir: &Path,
    id: &str,
    system_prompt: &str,
    permission: Permission,
    provider: Option<&DshProviderConfig>,
    disable_native_tools: bool,
) -> std::io::Result<DshLaunch> {
    let dir = base_dir.join(id);
    std::fs::create_dir_all(&dir)?;
    make_private_dir(&dir)?;

    let plugin = dir.join("sujinn-instructions.mjs");
    let patch = dir.join("sujinn-instructions.patch.json");

    let plugin_source = plugin_source(system_prompt, permission.sandbox_mode());
    write_private(&plugin, plugin_source.as_bytes())?;

    let mut patch_source = serde_json::json!([
        { "id": "permission", "disabled": true },
        {
            "insert": [
                { "id": "sujinn-instructions", "name": plugin.display().to_string() }
            ]
        },
        { "id": "acp", "inject": ["acpAppStartup", "sujinnPermissions"] }
    ]);
    if disable_native_tools {
        // 只保留 sujinn 固定工具（经 MCP 暴露）。这些 id 来自 dsh-base /
        // acp 默认配置，逐项禁用 DSH 自带的 shell、文件、Web、技能、子代理、
        // 工作流、待办、目标和提问工具。MCP 工具不是这些插件，不受影响。
        const NATIVE_TOOL_PLUGINS: &[&str] = &[
            "tool-bash",
            "tool-pwsh",
            "tool-jobs",
            "tool-fs",
            "tool-fs-search",
            "tool-skill",
            "tool-web",
            "tool-subagent",
            "tool-subagent-fork",
            "tool-subagent-control",
            "tool-agent-team",
            "tool-workflow",
            "tool-todo",
            "tool-goal",
            "skill",
            "skill-filesystem",
            "upstream-skills",
            "agent-instructions",
            "web",
            "web-search-deepseek",
            "web-deepseek-api",
            "web-fetch-http",
            "user-questions",
            "plan-mode",
            "goal",
            "goal-round-driver",
            "command-goal",
            "commands",
        ];
        let entries = patch_source
            .as_array_mut()
            .expect("launch patch is an array");
        for id in NATIVE_TOOL_PLUGINS {
            entries.push(serde_json::json!({ "id": id, "disabled": true }));
        }
    }
    if let Some(provider) = provider {
        let provider_id = provider.provider.clone();
        let base_url = provider.base_url.clone();
        let model = provider.model.clone();
        let api_key_env = provider.api_key_env.clone();
        let display_name = provider
            .display_name
            .clone()
            .unwrap_or_else(|| provider_id.clone());
        if let Some(acp) = patch_source
            .as_array_mut()
            .expect("launch patch is an array")
            .iter_mut()
            .find(|entry| entry["id"] == "acp")
        {
            acp["config"] = serde_json::json!({
                "provider": provider_id.clone(),
                "model": model.clone()
            });
        }
        patch_source
            .as_array_mut()
            .expect("launch patch is an array")
            .push(serde_json::json!({
                "insert": [{
                    "id": "sujinn-gateway-provider",
                    "name": "@deepseek-ai/dsh-llm-pi-ai/provider",
                    "config": {
                        "provider": provider_id.clone(),
                        "displayName": display_name.clone(),
                        "apiKeyEnv": api_key_env.clone(),
                        "api": "openai-completions",
                        "baseURL": base_url.clone(),
                        "models": [{"id": model.clone()}]
                    }
                }]
            }));
        patch_source
            .as_array_mut()
            .expect("launch patch is an array")
            .push(serde_json::json!({
                "id": "agent-default-model",
                "config": {
                    "provider": provider_id,
                    "model": model
                }
            }));
    }
    write_private(&patch, patch_source.to_string().as_bytes())?;

    Ok(DshLaunch { dir, patch })
}

/// 插件源码。系统提示用 JSON 字符串嵌入，保持 `{{...}}` 字面值（`interpolate: false`）。
pub fn plugin_source(system_prompt: &str, sandbox_mode: &str) -> String {
    let text = serde_json::to_string(system_prompt).unwrap_or_else(|_| "\"\"".to_string());
    let sandbox =
        serde_json::to_string(sandbox_mode).unwrap_or_else(|_| "\"workspace-write\"".to_string());
    format!(
        r#"export const inject = ['systemPrompt', 'sandboxPolicy', 'approval']

// sujinn 每次启动注入的插件；不要改用户的 DSH profile。
export function apply(ctx) {{
  const text = {text}
  if (text) {{
    ctx.systemPrompt.section({{ name: 'sujinn-instructions', order: 900, text, interpolate: false }})
  }}
  const wanted = {sandbox}
  ctx.on('agent/created', ({{ agent: {{ session }} }}) => {{
    const child = session.header.origin === 'subagent'
    const unsandboxed = () => ctx.sandboxPolicy.resolve({{ session }}).mode === 'danger-full-access'
    const approval = () => ctx.approval.overrideOf(session) ?? ctx.approval.config.policy ?? 'ask'
    // 已保存的会话可能带着更宽或更严的沙箱；统一改成 sujinn 这次要的模式。
    if (ctx.sandboxPolicy.resolve({{ session }}).mode !== wanted) {{
      session.append('sandbox/mode', {{ mode: wanted }})
    }}
    if (!child && approval() === 'never') {{
      session.append('approval/policy', {{ policy: 'ask' }})
    }}
    if (!child && approval() !== 'ask') {{
      throw new Error('DSH cannot apply this permission to the saved session. Start a new chat.')
    }}
  }})
  // 切换权限只能由 sujinn 决定；在 DSH 侧拒绝一切切换。
  if (!ctx.get('permissionPresets', false)) {{
    const names = ['read-only', 'workspace-write', 'danger-full-access']
    const sandbox = (session) => ctx.sandboxPolicy.resolve({{ session }}).mode
    const refuseSwitch = (session, name) => {{
      if (name !== sandbox(session)) {{
        throw new Error('sujinn sets the permission of this chat. Change it in sujinn.')
      }}
    }}
    ctx.provide('permissionPresets', {{
      names,
      defaultPreset: wanted,
      resolve: (name) => {{
        if (!names.includes(name)) throw new Error('Unknown DSH permission preset: ' + name)
        return {{ sandbox: name, approval: name === 'danger-full-access' ? 'never' : 'ask' }}
      }},
      current: (session) => (sandbox(session) === 'danger-full-access' ? 'custom' : sandbox(session)),
      set: refuseSwitch,
      apply: refuseSwitch
    }})
  }}
  ctx.provide('sujinnPermissions', {{}})
}}
"#
    )
}

#[cfg(unix)]
fn make_private_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn make_private_dir(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(path)?.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_writes_private_plugin_and_patch() {
        let dir = tempfile::tempdir().unwrap();
        let launch =
            prepare_launch(dir.path(), "attempt-1", "你是审阅者", Permission::ReadOnly).unwrap();

        let plugin =
            std::fs::read_to_string(dir.path().join("attempt-1/sujinn-instructions.mjs")).unwrap();
        assert!(plugin.contains(r#"const wanted = "read-only""#), "{plugin}");
        assert!(plugin.contains("sujinn-instructions"), "{plugin}");
        assert!(plugin.contains("permissionPresets"), "{plugin}");
        assert!(plugin.contains("interpolate: false"), "{plugin}");
        assert!(plugin.contains("你是审阅者"), "{plugin}");

        let patch: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(launch.patch_path()).unwrap()).unwrap();
        assert_eq!(patch[0]["id"], "permission");
        assert_eq!(patch[0]["disabled"], true);
        assert_eq!(patch[1]["insert"][0]["id"], "sujinn-instructions");
        assert_eq!(patch[2]["id"], "acp");
        assert!(launch.args().contains(&"--patch".to_string()));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [
                dir.path().join("attempt-1"),
                launch.patch_path().to_path_buf(),
            ] {
                let mode = std::fs::metadata(&path).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, if path.is_dir() { 0o700 } else { 0o600 });
            }
        }

        let launch_dir = launch.dir().to_path_buf();
        launch.cleanup();
        assert!(!launch_dir.exists());
    }

    #[test]
    fn system_prompt_is_embedded_as_a_json_literal() {
        let source = plugin_source("含 \"引号\" 与\n换行 {{model}}", "workspace-write");
        // JSON 字符串是合法的 JS 字符串字面量；{{...}} 原样保留。
        let needle = serde_json::to_string("含 \"引号\" 与\n换行 {{model}}").unwrap();
        assert!(source.contains(&needle), "{source}");
        assert!(!source.contains("{{model}}") || source.contains(&needle));
        assert!(
            source.contains(r#"const wanted = "workspace-write""#),
            "{source}"
        );
    }

    #[test]
    fn write_modes_map_to_dsh_sandbox_modes() {
        assert_eq!(Permission::ReadOnly.sandbox_mode(), "read-only");
        assert_eq!(Permission::Write.sandbox_mode(), "workspace-write");
    }

    #[test]
    fn provider_patch_adds_gateway_route_and_default_model() {
        let dir = tempfile::tempdir().unwrap();
        let provider = DshProviderConfig {
            provider: "sujinn-gateway".into(),
            base_url: "http://127.0.0.1:8787/v1".into(),
            model: "dev-model".into(),
            api_key_env: "SUJINN_TASK_TOKEN".into(),
            display_name: Some("sujinn gateway".into()),
        };
        let launch = prepare_launch_with_provider(
            dir.path(),
            "attempt-gw",
            "test prompt",
            Permission::Write,
            Some(&provider),
        )
        .unwrap();
        let patch: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(launch.patch_path()).unwrap()).unwrap();
        let entries = patch.as_array().unwrap();

        let route = entries
            .iter()
            .filter_map(|entry| entry.get("insert"))
            .filter_map(|insert| insert.as_array())
            .flatten()
            .find(|item| item["name"] == "@deepseek-ai/dsh-llm-pi-ai/provider")
            .expect("provider row inserted");
        assert_eq!(route["name"], "@deepseek-ai/dsh-llm-pi-ai/provider");
        assert_eq!(route["config"]["provider"], "sujinn-gateway");
        assert_eq!(route["config"]["baseURL"], "http://127.0.0.1:8787/v1");
        assert_eq!(route["config"]["apiKeyEnv"], "SUJINN_TASK_TOKEN");
        assert_eq!(route["config"]["models"][0]["id"], "dev-model");

        let default_model = entries
            .iter()
            .find(|entry| entry["id"] == "agent-default-model")
            .expect("default model override");
        assert_eq!(default_model["config"]["provider"], "sujinn-gateway");
        assert_eq!(default_model["config"]["model"], "dev-model");

        let acp = entries
            .iter()
            .find(|entry| entry["id"] == "acp")
            .expect("acp config override");
        assert_eq!(acp["config"]["provider"], "sujinn-gateway");
        assert_eq!(acp["config"]["model"], "dev-model");
        launch.cleanup();
    }

    #[test]
    fn fixed_tools_patch_disables_native_tools() {
        let dir = tempfile::tempdir().unwrap();
        let launch = prepare_launch_full(
            dir.path(),
            "attempt-tools",
            "test prompt",
            Permission::Write,
            None,
            true,
        )
        .unwrap();
        let patch: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(launch.patch_path()).unwrap()).unwrap();
        let entries = patch.as_array().unwrap();
        for id in [
            "tool-bash",
            "tool-fs",
            "tool-web",
            "tool-subagent",
            "tool-workflow",
            "tool-todo",
            "tool-goal",
            "user-questions",
        ] {
            let entry = entries
                .iter()
                .find(|entry| entry["id"] == id)
                .unwrap_or_else(|| panic!("missing disable for {id}"));
            assert_eq!(entry["disabled"], true, "{id}");
        }
        // 权限插件仍然禁用，MCP 工具注册表保留。
        assert!(
            entries
                .iter()
                .any(|entry| entry["id"] == "permission" && entry["disabled"] == true)
        );
        assert!(!entries.iter().any(|entry| entry["id"] == "tools"));
        launch.cleanup();
    }
}
