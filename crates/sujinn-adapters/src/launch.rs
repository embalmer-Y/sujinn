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
    let dir = base_dir.join(id);
    std::fs::create_dir_all(&dir)?;
    make_private_dir(&dir)?;

    let plugin = dir.join("sujinn-instructions.mjs");
    let patch = dir.join("sujinn-instructions.patch.json");

    let plugin_source = plugin_source(system_prompt, permission.sandbox_mode());
    write_private(&plugin, plugin_source.as_bytes())?;

    let patch_source = serde_json::json!([
        { "id": "permission", "disabled": true },
        {
            "insert": [
                { "id": "sujinn-instructions", "name": plugin.display().to_string() }
            ]
        },
        { "id": "acp", "inject": ["acpAppStartup", "sujinnPermissions"] }
    ]);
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
}
