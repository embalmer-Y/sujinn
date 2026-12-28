//! 固定工具：先实现文件类工具，全部限制在任务 staging 内。
//!
//! 约束来自 design-v2 §3.2/§4.3/§7：
//! - 不接受绝对路径、`..`、符号链接；
//! - 所有路径解析到 [Toolbox] 的 root 内；
//! - 创建新文件/复制到新路径不需要审批；覆盖、移动、删除必须显式审批；
//! - 大小、深度、条目数有上限。
//!
//! 文档/表格/OCR/Web 工具在后续模块实现；这里先把文件工具做成可测试、
//! 可供 MCP 适配层调用的 JSON 工具面。

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ToolError {
    #[error("approval required: {0}")]
    ApprovalRequired(&'static str),
    #[error("invalid tool input: {0}")]
    InvalidInput(String),
    #[error("invalid path: {0}")]
    InvalidPath(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    #[error("unsupported file type: {0}")]
    Unsupported(String),
    #[error("unknown tool: {0}")]
    UnknownTool(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type ToolResult<T> = std::result::Result<T, ToolError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalPolicy {
    Never,
    WhenOverwriting,
    Always,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct ToolSpec {
    pub id: &'static str,
    pub description: &'static str,
    pub approval: ApprovalPolicy,
}

/// 已实现的固定工具。模板 allowlist 中尚未实现的文档/OCR/Web 工具不在其中。
pub const TOOL_SPECS: &[ToolSpec] = &[
    ToolSpec {
        id: "file.list",
        description: "列出 staging 内一个目录的条目",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.read",
        description: "读取 staging 内的 UTF-8 文本文件",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.write",
        description: "在 staging 内写入文本文件，可创建目录",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "file.copy",
        description: "复制 staging 内的普通文件",
        approval: ApprovalPolicy::WhenOverwriting,
    },
    ToolSpec {
        id: "file.move",
        description: "移动/重命名 staging 内的普通文件",
        approval: ApprovalPolicy::Always,
    },
    ToolSpec {
        id: "file.delete",
        description: "删除 staging 内的普通文件",
        approval: ApprovalPolicy::Always,
    },
    ToolSpec {
        id: "file.hash",
        description: "计算 staging 内文件的 SHA-256",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.validate",
        description: "校验 staging 内路径参数并返回存在性/类型",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "file.dedupe",
        description: "递归查找 staging 内内容重复的普通文件（只读）",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "markdown.read",
        description: "读取 staging 内的 Markdown/文本文件",
        approval: ApprovalPolicy::Never,
    },
    ToolSpec {
        id: "markdown.write",
        description: "在 staging 内写入 Markdown/文本文件",
        approval: ApprovalPolicy::WhenOverwriting,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolLimits {
    /// 单次文本读取上限。
    pub max_read_bytes: u64,
    /// 单文件/写入/复制/hash 上限。
    pub max_file_bytes: u64,
    /// list/dedupe 一次处理的目录条目上限。
    pub max_entries: usize,
    /// 路径/递归深度上限。
    pub max_depth: usize,
}

impl Default for ToolLimits {
    fn default() -> Self {
        Self {
            max_read_bytes: 10 * 1024 * 1024,
            max_file_bytes: 200 * 1024 * 1024,
            max_entries: 10_000,
            max_depth: 32,
        }
    }
}

/// 一个任务的 staging 文件工具面。
#[derive(Debug, Clone)]
pub struct Toolbox {
    root: PathBuf,
    limits: ToolLimits,
}

#[derive(Debug, Deserialize)]
struct ListArgs {
    #[serde(default = "root_path")]
    path: String,
}

#[derive(Debug, Deserialize)]
struct DedupeArgs {
    #[serde(default = "root_path")]
    path: String,
}

#[derive(Debug, Deserialize)]
struct PathArgs {
    path: String,
}

#[derive(Debug, Deserialize)]
struct WriteArgs {
    path: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct CopyArgs {
    from: String,
    to: String,
}

fn root_path() -> String {
    ".".to_string()
}

impl Toolbox {
    pub fn new(root: impl AsRef<Path>) -> ToolResult<Self> {
        let root = root.as_ref();
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        if !root.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "tool root is not a directory: {}",
                root.display()
            )));
        }
        Ok(Self {
            root,
            limits: ToolLimits::default(),
        })
    }

    pub fn with_limits(mut self, limits: ToolLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn call(&self, tool: &str, args: Value, approved: bool) -> ToolResult<Value> {
        match tool {
            "file.list" => {
                let args: ListArgs = serde_json::from_value(args)?;
                self.list(&args.path)
            }
            "file.read" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.read(&args.path)
            }
            "file.write" => {
                let args: WriteArgs = serde_json::from_value(args)?;
                self.write(&args.path, args.content.as_bytes(), approved)
            }
            "file.copy" => {
                let args: CopyArgs = serde_json::from_value(args)?;
                self.copy(&args.from, &args.to, approved)
            }
            "file.move" => {
                let args: CopyArgs = serde_json::from_value(args)?;
                self.move_file(&args.from, &args.to, approved)
            }
            "file.delete" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.delete(&args.path, approved)
            }
            "file.hash" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.hash(&args.path)
            }
            "file.validate" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.validate(&args.path)
            }
            "file.dedupe" => {
                let args: DedupeArgs = serde_json::from_value(args)?;
                self.dedupe(&args.path)
            }
            "markdown.read" => {
                let args: PathArgs = serde_json::from_value(args)?;
                self.read(&args.path)
            }
            "markdown.write" => {
                let args: WriteArgs = serde_json::from_value(args)?;
                self.write(&args.path, args.content.as_bytes(), approved)
            }
            other => Err(ToolError::UnknownTool(other.to_string())),
        }
    }

    /// 解析 staging 内相对路径；拒绝绝对路径、`..`、符号链接和过深路径。
    fn resolve(&self, raw: &str) -> ToolResult<PathBuf> {
        if raw.trim().is_empty() {
            return Err(ToolError::InvalidPath("path must not be empty".into()));
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            return Err(ToolError::InvalidPath(format!(
                "absolute path is not allowed: {raw}"
            )));
        }
        let mut resolved = self.root.clone();
        let mut depth = 0usize;
        for component in path.components() {
            match component {
                Component::CurDir => {}
                Component::Normal(part) => {
                    depth += 1;
                    if depth > self.limits.max_depth {
                        return Err(ToolError::LimitExceeded(format!(
                            "path depth exceeds {}",
                            self.limits.max_depth
                        )));
                    }
                    resolved.push(part);
                    match fs::symlink_metadata(&resolved) {
                        Ok(meta) if meta.file_type().is_symlink() => {
                            return Err(ToolError::InvalidPath(format!(
                                "symlink is not allowed: {}",
                                self.relative(&resolved)
                            )));
                        }
                        Ok(_) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Err(error) => return Err(error.into()),
                    }
                }
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(ToolError::InvalidPath(format!(
                        "path escapes task workspace: {raw}"
                    )));
                }
            }
        }
        Ok(resolved)
    }

    fn ensure_parent(&self, target: &Path) -> ToolResult<()> {
        let parent = target
            .parent()
            .ok_or_else(|| ToolError::InvalidInput("target has no parent".into()))?;
        if parent == self.root {
            return Ok(());
        }
        let relative = parent
            .strip_prefix(&self.root)
            .map_err(|_| ToolError::InvalidPath("target escapes task workspace".into()))?;
        let mut current = self.root.clone();
        for component in relative.components() {
            let Component::Normal(part) = component else {
                return Err(ToolError::InvalidPath(
                    "target parent contains non-normal component".into(),
                ));
            };
            current.push(part);
            match fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err(ToolError::InvalidPath(format!(
                        "symlink is not allowed: {}",
                        self.relative(&current)
                    )));
                }
                Ok(meta) if !meta.is_dir() => {
                    return Err(ToolError::InvalidInput(format!(
                        "parent is not a directory: {}",
                        self.relative(&current)
                    )));
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    fs::create_dir(&current)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    }

    fn list(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "not a directory: {raw_path}"
            )));
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(&path)? {
            if entries.len() >= self.limits.max_entries {
                return Err(ToolError::LimitExceeded(format!(
                    "directory has more than {} entries",
                    self.limits.max_entries
                )));
            }
            let entry = entry?;
            let full = entry.path();
            let file_type = entry.file_type()?;
            let kind = if file_type.is_symlink() {
                "symlink"
            } else if file_type.is_dir() {
                "dir"
            } else {
                "file"
            };
            let bytes = if kind == "file" {
                Some(fs::symlink_metadata(&full)?.len())
            } else {
                None
            };
            entries.push(json!({
                "name": entry.file_name().to_string_lossy(),
                "path": self.relative(&full),
                "kind": kind,
                "bytes": bytes,
            }));
        }
        entries.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        Ok(json!({
            "path": self.relative(&path),
            "entries": entries,
        }))
    }

    fn read(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "not a regular file: {raw_path}"
            )));
        }
        if meta.len() > self.limits.max_read_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "file is {} bytes, max read is {}",
                meta.len(),
                self.limits.max_read_bytes
            )));
        }
        let bytes = fs::read(&path)?;
        let content = String::from_utf8(bytes).map_err(|_| {
            ToolError::Unsupported("file is not UTF-8 text; use a document tool".into())
        })?;
        let length = content.len();
        Ok(json!({
            "path": self.relative(&path),
            "bytes": length,
            "content": content,
        }))
    }

    fn write(&self, raw_path: &str, bytes: &[u8], approved: bool) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        if path == self.root {
            return Err(ToolError::InvalidPath("cannot write to root".into()));
        }
        if bytes.len() as u64 > self.limits.max_file_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "write is {} bytes, max file is {}",
                bytes.len(),
                self.limits.max_file_bytes
            )));
        }
        let existing = fs::symlink_metadata(&path).ok();
        if let Some(meta) = &existing {
            if meta.file_type().is_symlink() {
                return Err(ToolError::InvalidPath(format!(
                    "symlink is not allowed: {raw_path}"
                )));
            }
            if meta.is_dir() {
                return Err(ToolError::InvalidInput(format!(
                    "target is a directory: {raw_path}"
                )));
            }
            if !approved {
                return Err(ToolError::ApprovalRequired("file.write"));
            }
        }
        self.ensure_parent(&path)?;
        fs::write(&path, bytes)?;
        Ok(json!({
            "path": self.relative(&path),
            "bytes": bytes.len(),
            "overwritten": existing.is_some(),
        }))
    }

    fn copy(&self, from_raw: &str, to_raw: &str, approved: bool) -> ToolResult<Value> {
        let from = self.resolve(from_raw)?;
        let to = self.resolve(to_raw)?;
        let from_meta = fs::symlink_metadata(&from)?;
        if !from_meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "source is not a regular file: {from_raw}"
            )));
        }
        if from_meta.len() > self.limits.max_file_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "source is {} bytes, max file is {}",
                from_meta.len(),
                self.limits.max_file_bytes
            )));
        }
        let existing = fs::symlink_metadata(&to).ok();
        if let Some(meta) = &existing {
            if meta.file_type().is_symlink() {
                return Err(ToolError::InvalidPath(format!(
                    "symlink is not allowed: {to_raw}"
                )));
            }
            if meta.is_dir() {
                return Err(ToolError::InvalidInput(format!(
                    "target is a directory: {to_raw}"
                )));
            }
            if !approved {
                return Err(ToolError::ApprovalRequired("file.copy"));
            }
        }
        self.ensure_parent(&to)?;
        let bytes = fs::copy(&from, &to)?;
        Ok(json!({
            "from": self.relative(&from),
            "to": self.relative(&to),
            "bytes": bytes,
            "overwritten": existing.is_some(),
        }))
    }

    fn move_file(&self, from_raw: &str, to_raw: &str, approved: bool) -> ToolResult<Value> {
        if !approved {
            return Err(ToolError::ApprovalRequired("file.move"));
        }
        let from = self.resolve(from_raw)?;
        let to = self.resolve(to_raw)?;
        if from == self.root || to == self.root {
            return Err(ToolError::InvalidPath("cannot move root".into()));
        }
        let from_meta = fs::symlink_metadata(&from)?;
        if !from_meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "source is not a regular file: {from_raw}"
            )));
        }
        if let Ok(meta) = fs::symlink_metadata(&to)
            && meta.is_dir()
        {
            return Err(ToolError::InvalidInput(format!(
                "target is a directory: {to_raw}"
            )));
        }
        self.ensure_parent(&to)?;
        fs::rename(&from, &to)?;
        Ok(json!({
            "from": self.relative(&from),
            "to": self.relative(&to),
        }))
    }

    fn delete(&self, raw_path: &str, approved: bool) -> ToolResult<Value> {
        if !approved {
            return Err(ToolError::ApprovalRequired("file.delete"));
        }
        let path = self.resolve(raw_path)?;
        if path == self.root {
            return Err(ToolError::InvalidPath("cannot delete root".into()));
        }
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "only regular files can be deleted: {raw_path}"
            )));
        }
        fs::remove_file(&path)?;
        Ok(json!({
            "path": self.relative(&path),
            "deleted": true,
        }))
    }

    fn hash(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_file() {
            return Err(ToolError::Unsupported(format!(
                "not a regular file: {raw_path}"
            )));
        }
        let sha256 = sha256_file(&path, self.limits.max_file_bytes)?;
        Ok(json!({
            "path": self.relative(&path),
            "sha256": sha256,
            "bytes": meta.len(),
        }))
    }

    fn validate(&self, raw_path: &str) -> ToolResult<Value> {
        let path = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&path).ok();
        let (exists, kind, bytes) = match &meta {
            Some(meta) if meta.is_dir() => (true, "dir", None),
            Some(meta) if meta.is_file() => (true, "file", Some(meta.len())),
            Some(_) => (true, "other", None),
            None => (false, "missing", None),
        };
        Ok(json!({
            "path": self.relative(&path),
            "valid": true,
            "exists": exists,
            "kind": kind,
            "bytes": bytes,
        }))
    }

    fn dedupe(&self, raw_path: &str) -> ToolResult<Value> {
        let root = self.resolve(raw_path)?;
        let meta = fs::symlink_metadata(&root)?;
        if !meta.is_dir() {
            return Err(ToolError::InvalidInput(format!(
                "not a directory: {raw_path}"
            )));
        }
        let mut scanned = 0usize;
        let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((directory, depth)) = stack.pop() {
            for entry in fs::read_dir(&directory)? {
                scanned += 1;
                if scanned > self.limits.max_entries {
                    return Err(ToolError::LimitExceeded(format!(
                        "directory tree has more than {} entries",
                        self.limits.max_entries
                    )));
                }
                let entry = entry?;
                let file_type = entry.file_type()?;
                if file_type.is_symlink() {
                    continue;
                }
                if file_type.is_dir() {
                    if depth + 1 > self.limits.max_depth {
                        return Err(ToolError::LimitExceeded(format!(
                            "directory depth exceeds {}",
                            self.limits.max_depth
                        )));
                    }
                    stack.push((entry.path(), depth + 1));
                } else if file_type.is_file() {
                    let path = entry.path();
                    let sha256 = sha256_file(&path, self.limits.max_file_bytes)?;
                    groups.entry(sha256).or_default().push(self.relative(&path));
                }
            }
        }
        let duplicates: Vec<Value> = groups
            .into_iter()
            .filter(|(_, files)| files.len() > 1)
            .map(|(sha256, files)| json!({"sha256": sha256, "files": files}))
            .collect();
        Ok(json!({
            "path": self.relative(&root),
            "scanned_files": scanned,
            "duplicates": duplicates,
        }))
    }
}

fn sha256_file(path: &Path, max_bytes: u64) -> ToolResult<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        total = total.saturating_add(read as u64);
        if total > max_bytes {
            return Err(ToolError::LimitExceeded(format!(
                "file exceeds max size {max_bytes}"
            )));
        }
        hasher.update(&buffer[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(root: &Path) -> Toolbox {
        Toolbox::new(root).unwrap()
    }

    #[test]
    fn lists_reads_writes_hashes_and_copies() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());

        let written = toolbox
            .call(
                "file.write",
                json!({"path": "notes/a.txt", "content": "hello"}),
                false,
            )
            .unwrap();
        assert_eq!(written["bytes"], 5);
        assert_eq!(written["overwritten"], false);

        let read = toolbox
            .call("file.read", json!({"path": "notes/a.txt"}), false)
            .unwrap();
        assert_eq!(read["content"], "hello");

        let listed = toolbox
            .call("file.list", json!({"path": "notes"}), false)
            .unwrap();
        assert_eq!(listed["entries"].as_array().unwrap().len(), 1);
        assert_eq!(listed["entries"][0]["name"], "a.txt");

        let hash = toolbox
            .call("file.hash", json!({"path": "notes/a.txt"}), false)
            .unwrap();
        assert_eq!(hash["sha256"].as_str().unwrap().len(), 64);

        toolbox
            .call(
                "file.copy",
                json!({"from": "notes/a.txt", "to": "notes/b.txt"}),
                false,
            )
            .unwrap();
        let copied = toolbox
            .call("file.read", json!({"path": "notes/b.txt"}), false)
            .unwrap();
        assert_eq!(copied["content"], "hello");

        let validated = toolbox
            .call("file.validate", json!({"path": "notes/b.txt"}), false)
            .unwrap();
        assert_eq!(validated["valid"], true);
        assert_eq!(validated["kind"], "file");
    }

    #[test]
    fn overwrite_move_and_delete_need_approval() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "one"}),
                false,
            )
            .unwrap();
        let error = toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "two"}),
                false,
            )
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.write")));

        toolbox
            .call(
                "file.write",
                json!({"path": "a.txt", "content": "two"}),
                true,
            )
            .unwrap();

        let error = toolbox
            .call("file.move", json!({"from": "a.txt", "to": "b.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.move")));
        toolbox
            .call("file.move", json!({"from": "a.txt", "to": "b.txt"}), true)
            .unwrap();

        let error = toolbox
            .call("file.delete", json!({"path": "b.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::ApprovalRequired("file.delete")));
        toolbox
            .call("file.delete", json!({"path": "b.txt"}), true)
            .unwrap();
    }

    #[test]
    fn rejects_path_traversal_and_absolute_paths() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        for path in ["../outside.txt", "/etc/passwd", "a/../../outside.txt"] {
            let error = toolbox
                .call("file.read", json!({"path": path}), false)
                .unwrap_err();
            assert!(
                matches!(error, ToolError::InvalidPath(_)),
                "{path}: {error}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_components() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "file.write",
                json!({"path": "real.txt", "content": "x"}),
                false,
            )
            .unwrap();
        symlink(dir.path().join("real.txt"), dir.path().join("link.txt")).unwrap();
        let error = toolbox
            .call("file.read", json!({"path": "link.txt"}), false)
            .unwrap_err();
        assert!(matches!(error, ToolError::InvalidPath(_)));
        let listed = toolbox
            .call("file.list", json!({"path": "."}), false)
            .unwrap();
        assert!(
            listed["entries"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["kind"] == "symlink")
        );
    }

    #[test]
    fn enforces_limits() {
        let dir = tempfile::tempdir().unwrap();
        let limits = ToolLimits {
            max_file_bytes: 4,
            max_read_bytes: 4,
            max_entries: 10,
            max_depth: 4,
        };
        let toolbox = tools(dir.path()).with_limits(limits);
        let error = toolbox
            .call(
                "file.write",
                json!({"path": "too-long.txt", "content": "12345"}),
                false,
            )
            .unwrap_err();
        assert!(matches!(error, ToolError::LimitExceeded(_)));
    }

    #[test]
    fn dedupe_finds_duplicate_content() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        for (path, content) in [
            ("a.txt", "same"),
            ("sub/b.txt", "same"),
            ("c.txt", "different"),
        ] {
            toolbox
                .call(
                    "file.write",
                    json!({"path": path, "content": content}),
                    false,
                )
                .unwrap();
        }
        let result = toolbox
            .call("file.dedupe", json!({"path": "."}), false)
            .unwrap();
        let duplicates = result["duplicates"].as_array().unwrap();
        assert_eq!(duplicates.len(), 1);
        assert_eq!(duplicates[0]["files"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn markdown_tools_use_text_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        toolbox
            .call(
                "markdown.write",
                json!({"path": "brief.md", "content": "# 标题"}),
                false,
            )
            .unwrap();
        let read = toolbox
            .call("markdown.read", json!({"path": "brief.md"}), false)
            .unwrap();
        assert_eq!(read["content"], "# 标题");
    }

    #[test]
    fn unknown_tool_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let toolbox = tools(dir.path());
        let error = toolbox.call("shell", json!({}), false).unwrap_err();
        assert!(matches!(error, ToolError::UnknownTool(_)));
    }
}
